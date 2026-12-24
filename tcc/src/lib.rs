//! TERA Custom Cooldowns, rewritten in Rust.
//!
//! This part knows the game: it reads packets, keeps the state every window shows and
//! decides what to do. It draws nothing and sends nothing itself; it leaves `Action`s
//! for the toolbox to carry out and marks the windows that must be redrawn.
//!
//! Everything lives in one [`Tcc`]. Each part of TCC is a module with a `State` (a field
//! of `Tcc`) and a [`Module`] entry saying which packets it wants.
#![allow(clippy::too_many_arguments, clippy::type_complexity)]

pub mod abnormality;
pub mod actions;
pub mod buffs;
pub mod character;
pub mod chat;
pub mod civil_unrest;
pub mod class;
pub mod cooldowns;
pub mod dashboard;
pub mod db;
pub mod enums;
pub mod files;
pub mod flight;
pub mod floating;
pub mod game;
pub mod group;
pub mod interop;
pub mod lfg;
pub mod loot;
pub mod notifications;
pub mod npc;
pub mod packet;
pub mod perf;
pub mod player_menu;
pub mod settings;
pub mod skill;
pub mod testing;
pub mod text;
pub mod visibility;

pub use abnormality::{Abnormality, AbnormalityDuration};
pub use actions::{Action, Answer, GameAction, HttpRequest, Question, UiAction, WindowId};
pub use enums::*;
pub use packet::{Packet, Read, Row};
pub use settings::{HotKey, Settings};
pub use skill::{Cooldown, Skill, SkillWithEffect};

pub use db::Db;
use std::{collections::{BTreeSet, HashMap, VecDeque}, path::{Path, PathBuf}, sync::{Arc, Mutex, MutexGuard}};

/// Something that happened inside TCC that more than one part reacts to.
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// The names and texts of a language were loaded.
    DbLoaded,
    /// The game connected to a server, or left it.
    Connected, Disconnected,
    /// A character entered the world. `game.me` is already filled in.
    LoggedIn,
    /// Back to the character list (or the connection ended).
    LoggedOut,
    LoadingScreen(bool),
    Encounter(bool),
    Combat(bool),
    /// The character died or got up.
    Alive(bool),
    Teleported,
    /// The player used a skill: windows light up for a while.
    SkillStarted,
    /// The party changed: made, updated or ended.
    Group(game::GroupChange),
    LeaderChanged,
    CoinsChanged,
    /// Which class-specific things apply changed (login, or a different character).
    ClassChanged(Class),
    /// The game's own chat box opened or closed; the mouse is free or not.
    InGameChat(bool), InGameUi(bool),
    /// Someone saved a change in the settings.
    Settings,
    /// The TERA window gained or lost the focus.
    Foreground(bool),
    Http { id: u64, result: Result<String, String> },
    Query { id: u64, value: String },
    Answer { tag: &'static str, data: u64, answer: Answer },
    /// A shortcut of the settings was pressed (see `interop::hotkeys`).
    HotKey(HotKey),
    /// Another mod handed over a message to show (`tcc notify`, private and translated chat).
    ChatMessage { author: String, channel: u32, message: String },
    TranslatedMessage { author: String, channel: u32, message: String, gm: bool },
}

/// One part of TCC: the packets it wants and what it does with them, with events and with time.
pub struct Module {
    pub name: &'static str,
    pub packets: &'static [&'static str],
    /// Layouts for packets the toolbox can't read by itself: `(packet, layout)`.
    pub layouts: &'static [(&'static str, &'static str)],
    pub on_packet: fn(&mut Tcc, &Packet),
    pub on_event: fn(&mut Tcc, &Event),
    /// Called about ten times a second.
    pub on_tick: fn(&mut Tcc),
}
impl Module {
    /// A part that does nothing yet; fill in what it needs with `..Module::new(name)`.
    pub const fn new(name: &'static str) -> Self {
        Self { name, packets: &[], layouts: &[], on_packet: |_, _| {}, on_event: |_, _| {}, on_tick: |_| {} }
    }
}
/// In the order they see each packet: the game's own state first, then the windows.
pub static MODULES: &[&Module] = &[
    &game::MODULE, &game::daily::MODULE, &visibility::MODULE, &class::MODULE, &cooldowns::MODULE, &character::MODULE, &buffs::MODULE,
    &npc::MODULE, &group::MODULE, &flight::MODULE, &civil_unrest::MODULE, &loot::MODULE, &lfg::MODULE, &player_menu::MODULE,
    &chat::MODULE, &dashboard::MODULE, &notifications::MODULE, &perf::MODULE, &floating::MODULE, &interop::MODULE,
];
/// Every packet TCC reads, once.
pub fn packets() -> BTreeSet<&'static str> { MODULES.iter().flat_map(|m| m.packets).copied().collect() }
/// Layouts the toolbox lacks, from every module.
pub fn layouts() -> Vec<(&'static str, &'static str)> {
    packet::EXTRA_LAYOUTS.iter().chain(MODULES.iter().flat_map(|m| m.layouts)).copied().collect()
}

/// Everything TCC knows. One per app, behind a [`Shared`] lock.
pub struct Tcc {
    /// The time of the packet or tick being handled, in ms since 1970. Use this, never the clock.
    pub now: i64,
    pub settings: Settings,
    pub db: Arc<Db>,
    /// The folder with TCC's own files (settings, characters, layouts, downloaded data).
    pub folder: PathBuf,
    pub game: game::Game,
    pub daily: game::daily::State,
    pub visibility: visibility::State,
    pub class: class::State,
    pub cooldowns: cooldowns::State,
    pub character: character::State,
    pub buffs: buffs::State,
    pub npc: npc::State,
    pub group: group::State,
    pub flight: flight::State,
    pub civil_unrest: civil_unrest::State,
    pub loot: loot::State,
    pub lfg: lfg::State,
    pub player_menu: player_menu::State,
    pub chat: chat::State,
    pub dashboard: dashboard::State,
    pub notifications: notifications::State,
    pub perf: perf::State,
    pub floating: floating::State,
    pub interop: interop::State,
    /// Questions waiting for the player, oldest first.
    pub questions: VecDeque<Question>,
    settings_changed_at: Option<i64>,
    actions: Vec<Action>,
    events: VecDeque<Event>,
    dirty: BTreeSet<WindowId>,
    dirty_all: bool,
    next_id: u64,
    routes: HashMap<&'static str, Vec<&'static Module>>,
}
impl Tcc {
    /// Start with the settings saved in `folder`. The names and texts come later, with [`Tcc::set_db`].
    pub fn open(folder: &Path, now: i64) -> Self {
        let path = folder.join(settings::FILE);
        let loaded = if path.exists() { Settings::load(&path) } else { Ok(Settings::default()) };
        let problem = loaded.as_ref().err().map(|error| format!("{error:#}"));
        if problem.is_some() {
            // Keep the unreadable file for the player instead of writing over it.
            let _ = std::fs::rename(&path, folder.join("tcc-settings.broken.json"));
        }
        let mut this = Self::with(loaded.unwrap_or_default(), Arc::new(Db::default()), folder.into(), now);
        if let Some(problem) = problem { this.log(format!("Could not read the settings, starting with fresh ones. {problem}")); }
        this
    }
    pub fn with(settings: Settings, db: Arc<Db>, folder: PathBuf, now: i64) -> Self {
        let mut routes: HashMap<&'static str, Vec<&'static Module>> = HashMap::new();
        for module in MODULES { for packet in module.packets { routes.entry(packet).or_default().push(module); } }
        Self {
            now, settings, db, folder,
            game: Default::default(), daily: Default::default(), visibility: Default::default(), class: Default::default(),
            cooldowns: Default::default(), character: Default::default(), buffs: Default::default(), npc: Default::default(),
            group: Default::default(), flight: Default::default(), civil_unrest: Default::default(), loot: Default::default(),
            lfg: Default::default(), player_menu: Default::default(), chat: Default::default(), dashboard: Default::default(),
            notifications: Default::default(), perf: Default::default(), floating: Default::default(), interop: Default::default(),
            questions: VecDeque::new(), settings_changed_at: None, actions: vec![], events: VecDeque::new(), dirty: BTreeSet::new(),
            dirty_all: true, next_id: 1, routes,
        }
    }

    // ---- driven from outside
    /// Handle one packet and everything that follows from it.
    pub fn packet(&mut self, packet: &Packet) {
        self.now = self.now.max(packet.time);
        for module in self.routes.get(packet.name).cloned().unwrap_or_default() { (module.on_packet)(self, packet); }
        self.settle();
    }
    /// Let time pass. Call about ten times a second.
    pub fn tick(&mut self, now: i64) {
        self.now = self.now.max(now);
        for module in MODULES { (module.on_tick)(self); }
        self.settle();
        // A slider moves the settings many times a second; the file is written once it rests.
        if self.settings_changed_at.is_some_and(|at| now - at > 1000) { self.save_settings(); }
    }
    /// Tell every part about something that happened outside (an answer, a shortcut, a web reply).
    pub fn event(&mut self, event: Event) { self.events.push_back(event); self.settle(); }
    fn settle(&mut self) {
        // Events may cause events; a loop of them must not hang the game.
        for _ in 0..1000 {
            let Some(event) = self.events.pop_front() else { return };
            for module in MODULES { (module.on_event)(self, &event); }
        }
        self.events.clear();
        self.log("Too many events in a row; the rest were dropped.");
    }
    pub fn set_db(&mut self, db: Arc<Db>) { self.db = db; self.emit(Event::DbLoaded); self.touch_all(); self.settle(); }
    pub fn take_actions(&mut self) -> Vec<Action> { std::mem::take(&mut self.actions) }
    pub fn has_actions(&self) -> bool { !self.actions.is_empty() }
    /// The windows to redraw since the last call; `None` for all of them.
    pub fn take_dirty(&mut self) -> Option<BTreeSet<WindowId>> {
        let windows = std::mem::take(&mut self.dirty);
        if std::mem::take(&mut self.dirty_all) { None } else { Some(windows) }
    }
    pub fn is_dirty(&self) -> bool { self.dirty_all || !self.dirty.is_empty() }

    // ---- used by the parts
    /// Tell the other parts, once the current packet is done.
    pub fn emit(&mut self, event: Event) { self.events.push_back(event); }
    /// This window shows something that changed.
    pub fn touch(&mut self, window: WindowId) { self.dirty.insert(window); }
    pub fn touch_all(&mut self) { self.dirty_all = true; }
    pub fn act(&mut self, action: Action) { self.actions.push(action); }
    pub fn send(&mut self, action: GameAction) { self.act(Action::Game(action)); }
    pub fn ui(&mut self, action: UiAction) { self.act(Action::Ui(action)); }
    pub fn log(&mut self, text: impl Into<String>) { self.act(Action::Log(text.into())); }
    /// Start a web request; its answer is an `Event::Http` with the returned id.
    pub fn http(&mut self, request: HttpRequest) -> u64 {
        let id = self.id();
        self.act(Action::Http { id, request });
        id
    }
    /// Read a value from the game's data file; its answer is an `Event::Query` with the returned id.
    pub fn query(&mut self, path: &str, arguments: Vec<String>, attribute: &str) -> u64 {
        let id = self.id();
        self.act(Action::Query { id, path: path.into(), arguments, attribute: attribute.into() });
        id
    }
    /// A number not used before in this run.
    pub fn id(&mut self) -> u64 { self.next_id += 1; self.next_id }
    /// Ask the player something. The answer is an `Event::Answer` with the same tag and data.
    pub fn ask(&mut self, tag: &'static str, data: u64, title: &str, text: &str, kind: MessageBoxType) {
        self.questions.push_back(Question { tag, data, title: title.into(), text: text.into(), kind });
        self.touch(WindowId::MessageBox);
        self.ui(UiAction::Show(WindowId::MessageBox));
    }
    pub fn answer(&mut self, answer: Answer) {
        let Some(question) = self.questions.pop_front() else { return };
        self.touch(WindowId::MessageBox);
        if self.questions.is_empty() { self.ui(UiAction::Hide(WindowId::MessageBox)); }
        self.event(Event::Answer { tag: question.tag, data: question.data, answer });
    }
    /// `Log.N`: a notification. Returns its number, for updating it later.
    pub fn notify(&mut self, title: &str, text: &str, kind: NotificationType) -> i32 {
        notifications::add(self, title, text, kind, -1, NotificationTemplate::Default, -1)
    }
    /// `Log.Chat`: a line in TCC's own chat windows.
    pub fn say(&mut self, text: &str) { chat::add_tcc_message(self, text); }
    /// Change the settings. Saves them soon after and tells every part.
    pub fn edit_settings(&mut self, change: impl FnOnce(&mut Settings)) {
        change(&mut self.settings);
        self.settings_changed_at = Some(self.now);
        self.emit(Event::Settings);
        self.touch_all();
        self.settle();
    }
    /// Remember a window's place or size without telling every part.
    pub fn edit_quietly(&mut self, change: impl FnOnce(&mut Settings)) {
        change(&mut self.settings);
        self.settings_changed_at = Some(self.now);
    }
    /// Change what a window saves for itself: its place, size or buttons. Only that window is redrawn.
    pub fn edit_window(&mut self, id: WindowId, change: impl FnOnce(&mut settings::WindowBase, Class)) {
        let class = self.my_class();
        if let Some(window) = self.window_mut(id) { change(window, class); }
        self.settings_changed_at = Some(self.now);
        self.touch(id);
    }
    pub fn save_settings(&mut self) {
        self.settings_changed_at = None;
        if let Err(error) = self.settings.save(&self.folder.join(settings::FILE)) { self.log(format!("Could not save the settings: {error:#}")); }
    }
    /// TCC ends: don't wait any longer with settings that changed just now.
    pub fn finish(&mut self) { if self.settings_changed_at.is_some() { self.save_settings(); } }
    /// Write everything that has to survive a restart.
    pub fn save_all(&mut self) {
        self.save_settings();
        dashboard::save_characters(self);
        cooldowns::save(self);
    }

    /// The saved settings every window shares.
    pub fn window(&self, id: WindowId) -> Option<&settings::WindowBase> {
        let s = &self.settings;
        Some(match id {
            WindowId::Cooldowns => &s.cooldown_window_settings, WindowId::Character => &s.character_window_settings,
            WindowId::Boss => &s.npc_window_settings, WindowId::Buffs => &s.buff_window_settings, WindowId::Group => &s.group_window_settings,
            WindowId::Class => &s.class_window_settings, WindowId::CivilUnrest => &s.civil_unrest_window_settings,
            WindowId::FloatingButton => &s.floating_button_settings, WindowId::NotificationArea => &s.notification_area_settings,
            WindowId::Flight => &s.flight_gauge_window_settings, WindowId::PerfMonitor => &s.perf_monitor_settings,
            WindowId::LootDistribution => &s.loot_distribution_window_settings, WindowId::Lfg => &s.lfg_window_settings,
            WindowId::Chat(index) => s.chat_windows_settings.get(index)?,
            _ => return None,
        })
    }
    pub fn window_mut(&mut self, id: WindowId) -> Option<&mut settings::WindowBase> {
        let s = &mut self.settings;
        Some(match id {
            WindowId::Cooldowns => &mut s.cooldown_window_settings, WindowId::Character => &mut s.character_window_settings,
            WindowId::Boss => &mut s.npc_window_settings, WindowId::Buffs => &mut s.buff_window_settings, WindowId::Group => &mut s.group_window_settings,
            WindowId::Class => &mut s.class_window_settings, WindowId::CivilUnrest => &mut s.civil_unrest_window_settings,
            WindowId::FloatingButton => &mut s.floating_button_settings, WindowId::NotificationArea => &mut s.notification_area_settings,
            WindowId::Flight => &mut s.flight_gauge_window_settings, WindowId::PerfMonitor => &mut s.perf_monitor_settings,
            WindowId::LootDistribution => &mut s.loot_distribution_window_settings, WindowId::Lfg => &mut s.lfg_window_settings,
            WindowId::Chat(index) => s.chat_windows_settings.get_mut(index)?,
            _ => return None,
        })
    }
    /// The class of the logged-in character, whose window places apply.
    pub fn my_class(&self) -> Class { self.game.me.class }
}

/// The one `Tcc` of the app, used by the packet worker and by the windows.
#[derive(Clone)]
pub struct Shared(Arc<Mutex<Tcc>>);
impl Shared {
    pub fn new(tcc: Tcc) -> Self { Self(Arc::new(Mutex::new(tcc))) }
    /// Keep this short: the packets wait while it is held.
    pub fn lock(&self) -> MutexGuard<'_, Tcc> { self.0.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) }
}
