//! What the mod shares with its two windows, and what they ask of it.
use super::{hotkeys::Hotkeys, store::Scope};
use crate::{
    screens::Bell,
    settings::{Bank, Settings},
};
use anyhow::Result;
use serde_json::Value;
use std::{
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    Good,
    Warning,
    Error,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Report {
    /// Goes up with every report, also when the text is the same.
    pub number: u64,
    pub text: String,
    pub level: Level,
}
/// A saved item or servant.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Thing {
    /// The slot, or the kind of servant.
    pub place: String,
    pub name: String,
    /// Whether it is worn, or out, right now.
    pub here: bool,
}
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Preset {
    pub name: String,
    pub icon: String,
    /// Empty if nobody chose one.
    pub color: String,
    pub hotkey: String,
    pub on_bar: bool,
    pub scope: Scope,
    /// A shared preset this character hasn't saved yet.
    pub unsaved: bool,
    /// Who saved a shared preset.
    pub characters: Vec<String>,
    /// These two are in the order of `PARTS`: whether a part is switched, and whether it is so now.
    pub parts: [bool; 7],
    pub matches: [Option<bool>; 7],
    /// Everything that can be compared is the way the preset wants it.
    pub active: bool,
    /// Nothing if it isn't saved.
    pub equip: Option<Vec<Thing>>,
    pub costume: Vec<Thing>,
    pub servants: Vec<Thing>,
    pub card_preset: Option<i64>,
    pub talents: Option<i64>,
    pub crests: Option<usize>,
    pub polish: Option<usize>,
    /// What the player has to switch in the game once.
    pub missing: Vec<String>,
}
/// How things are in the game. Nothing where the game hasn't said yet.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Current {
    pub equip: Option<usize>,
    pub card_preset: Option<i64>,
    pub talents: Option<i64>,
    pub crests: Option<usize>,
    pub polish: Option<usize>,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Learned {
    pub pages: usize,
    pub page_template: bool,
    pub polish: usize,
    pub polish_template: bool,
}
#[derive(Clone, Debug, Default, PartialEq)]
pub struct View {
    /// Goes up with every new view.
    pub number: u64,
    pub character: Option<String>,
    pub busy: bool,
    pub in_combat: bool,
    /// The character talks to an NPC, trades, crafts and so on.
    pub interacting: bool,
    pub current: Current,
    pub presets: Vec<Preset>,
    pub report: Option<Report>,
    pub learned: Learned,
    /// Keys another program has.
    pub taken_keys: Vec<String>,
}
/// Which windows should be open. A number that went up asks for something once.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Windows {
    pub bar: bool,
    pub manager: bool,
    /// Close the bar and open a new one.
    pub new_bar: u64,
    /// Bring the manager to the front.
    pub raise_manager: u64,
    /// Put both back in the middle of the screen.
    pub center: u64,
    /// Say how the bar is doing.
    pub test_bar: u64,
    /// Open the editor of this preset.
    pub edit: (u64, String),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Chat,
    Bar,
    Manager,
    Hotkey,
}
/// What the player did in a window.
#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    Apply(String, Source),
    /// A preset's key.
    Press(String),
    Save(String),
    Delete(String),
    Rename(String, String),
    /// Down if true, else up.
    Move(String, bool),
    Copy(String),
    SetScope(String, Scope),
    /// Some of `icon`, `color`, `hotkey`, `showOnBar` and `parts`.
    Update(String, Value),
    Set(&'static str, Value),
    Forget,
    AddIcon { name: String, svg: String, tint: bool, preset: Option<String> },
    TintIcon(String, bool),
    DeleteIcon(String),
    /// One preset, or everything if there is no name.
    Export(Option<String>, PathBuf),
    Import(PathBuf),
    OpenManager,
    CloseManager,
    ToggleBar,
    CloseBar,
    NewBar,
    Center,
    TestBar,
    /// The bar's answer to `test_bar`.
    BarSays(String),
    BarLog(String),
}

pub struct Screen {
    pub settings: Arc<Settings>,
    /// The game's process, or 0 if there is none.
    pub game: u32,
    /// Rings for the windows when `view` or `windows` changes.
    pub bell: Bell,
    pub(super) view: Mutex<Arc<View>>,
    pub(super) windows: Mutex<Windows>,
    pub(super) inbox: Mutex<Vec<Action>>,
    /// Whether a character is in the world, and which one.
    pub(super) player: Mutex<(bool, Option<String>)>,
    pub(super) hotkeys: Mutex<Option<Hotkeys>>,
    /// The manager is on the screen, not just open.
    manager_seen: AtomicBool,
    bank: Option<Arc<Bank>>,
}
impl Screen {
    pub(super) fn new(settings: Arc<Settings>, game: u32, bank: Option<Arc<Bank>>) -> Arc<Self> {
        Arc::new(Self {
            settings,
            game,
            bell: Bell::default(),
            view: Mutex::default(),
            windows: Mutex::default(),
            inbox: Mutex::default(),
            player: Mutex::default(),
            hotkeys: Mutex::default(),
            manager_seen: AtomicBool::new(false),
            bank,
        })
    }
    pub fn view(&self) -> Arc<View> {
        self.view.lock().unwrap().clone()
    }
    pub fn windows(&self) -> Windows {
        self.windows.lock().unwrap().clone()
    }
    /// The bar is only for the world, not for the character selection.
    pub fn in_game(&self) -> bool {
        self.player.lock().unwrap().0
    }
    pub fn send(&self, action: Action) {
        self.inbox.lock().unwrap().push(action);
        if let Some(bank) = &self.bank {
            bank.wake_all();
        }
    }
    pub fn manager_seen(&self, seen: bool) {
        self.manager_seen.store(seen, Ordering::Release);
    }
    pub(super) fn is_manager_seen(&self) -> bool {
        self.manager_seen.load(Ordering::Acquire) && self.windows.lock().unwrap().manager
    }
    /// Remembers where a window is, in desktop pixels.
    pub fn keep_place(&self, key: &str, value: Value) -> Result<()> {
        if self.settings.data_shared()["gui"][key] == value {
            return Ok(());
        }
        self.settings.mutate(true, |data| {
            data["gui"][key] = value;
            Ok(())
        })
    }
    pub(super) fn change_windows(&self, change: impl FnOnce(&mut Windows)) {
        change(&mut self.windows.lock().unwrap());
        self.bell.ring();
        if let Some(bank) = &self.bank {
            bank.wake_windows();
        }
    }
    /// Closes the windows and gives the keys back.
    pub(super) fn close(&self) {
        *self.hotkeys.lock().unwrap() = None;
        self.change_windows(|windows| (windows.bar, windows.manager) = (false, false));
    }
    /// Windows without a game, for tests and pictures.
    #[doc(hidden)]
    pub fn sample(settings: Arc<Settings>, view: View) -> Arc<Self> {
        let screen = Self::new(settings, 0, None);
        *screen.player.lock().unwrap() = (true, view.character.clone());
        screen.show(view);
        screen.change_windows(|windows| (windows.bar, windows.manager) = (true, true));
        screen
    }
    #[doc(hidden)]
    pub fn show(&self, mut view: View) {
        {
            let mut shown = self.view.lock().unwrap();
            view.number = shown.number + 1;
            *shown = Arc::new(view);
        }
        self.bell.ring();
    }
    #[doc(hidden)]
    pub fn take_actions(&self) -> Vec<Action> {
        std::mem::take(&mut self.inbox.lock().unwrap())
    }
}
