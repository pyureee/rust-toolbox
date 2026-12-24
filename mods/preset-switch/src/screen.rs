//! What the mod shares with its two windows, and what they ask of it.
use anyhow::Result;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
};
use toolbox_plugin::{api, desk::Desk, settings::Settings};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Scope {
    #[default]
    Character,
    Shared,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Level {
    #[default]
    Good,
    Warning,
    Error,
}
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Report {
    /// Goes up with every report, also when the text is the same.
    pub number: u64,
    pub text: String,
    pub level: Level,
}
/// A saved item or servant.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Thing {
    /// The slot, or the kind of servant.
    pub place: String,
    pub name: String,
    /// Whether it is worn, or out, right now.
    pub here: bool,
}
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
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
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Current {
    pub equip: Option<usize>,
    pub card_preset: Option<i64>,
    pub talents: Option<i64>,
    pub crests: Option<usize>,
    pub polish: Option<usize>,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Learned {
    pub pages: usize,
    pub page_template: bool,
    pub polish: usize,
    pub polish_template: bool,
}
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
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
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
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
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Source {
    Chat,
    Bar,
    Manager,
    Hotkey,
}
/// What the player did in a window.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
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
    Set(String, Value),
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

/// What goes over the desk to the mod.
#[derive(Serialize, Deserialize)]
pub(crate) enum Order {
    Do(Action),
    ManagerSeen(bool),
}
/// What goes over the desk to the windows.
pub(crate) fn shown(view: &View, windows: &Windows, in_game: bool) -> Value {
    json!({"view":view,"windows":windows,"inGame":in_game})
}
/// The same, read again.
#[derive(Default)]
struct Shown {
    from: Arc<Value>,
    view: Arc<View>,
    windows: Windows,
    in_game: bool,
}

/// The windows' end of the desk.
pub struct Screen {
    /// Its bell rings when `view` or `windows` changes.
    pub desk: Arc<Desk>,
    pub settings: Arc<Settings>,
    /// The game's process, or 0 if there is none.
    pub game: u32,
    shown: Mutex<Shown>,
    /// What the mod knows about the manager.
    manager_seen: AtomicBool,
    /// The other end, if there is no mod.
    sample: Option<Arc<dyn api::Desk>>,
}
impl Screen {
    pub fn new(desk: Arc<Desk>, settings: Arc<Settings>) -> Arc<Self> {
        Arc::new(Self::over(desk, settings))
    }
    fn over(desk: Arc<Desk>, settings: Arc<Settings>) -> Self {
        Self {
            game: desk.game as u32,
            desk,
            settings,
            shown: Mutex::default(),
            manager_seen: AtomicBool::new(false),
            sample: None,
        }
    }
    fn shown<R>(&self, read: impl FnOnce(&Shown) -> R) -> R {
        let mut shown = self.shown.lock().unwrap();
        let now = self.desk.view();
        if !Arc::ptr_eq(&shown.from, &now) {
            *shown = Shown {
                view: Arc::new(View::deserialize(&now["view"]).unwrap_or_default()),
                windows: Windows::deserialize(&now["windows"]).unwrap_or_default(),
                in_game: now["inGame"] == true,
                from: now,
            };
        }
        read(&shown)
    }
    pub fn view(&self) -> Arc<View> {
        self.shown(|shown| shown.view.clone())
    }
    pub fn windows(&self) -> Windows {
        self.shown(|shown| shown.windows.clone())
    }
    /// The bar is only for the world, not for the character selection.
    pub fn in_game(&self) -> bool {
        self.shown(|shown| shown.in_game)
    }
    pub fn send(&self, action: Action) {
        self.order(&Order::Do(action));
    }
    fn order(&self, order: &Order) {
        match serde_json::to_value(order) {
            Ok(order) => self.desk.send(order),
            Err(error) => eprintln!("Preset Switch: {error}"),
        }
    }
    pub fn manager_seen(&self, seen: bool) {
        if self.manager_seen.swap(seen, Ordering::AcqRel) != seen {
            self.order(&Order::ManagerSeen(seen));
        }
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
    /// Windows without a game, for tests and pictures.
    #[doc(hidden)]
    pub fn sample(settings: Arc<Settings>, view: View) -> Arc<Self> {
        let desk = Desk::new(crate::ID, 0, Arc::new(|| ()));
        let screen = Arc::new(Self { sample: Some(desk.seat()), ..Self::over(desk, settings) });
        screen.show(view);
        screen
    }
    #[doc(hidden)]
    pub fn show(&self, mut view: View) {
        if let Some(desk) = &self.sample {
            view.number = self.view().number + 1;
            desk.show(shown(&view, &Windows { bar: true, manager: true, ..Windows::default() }, true));
        }
    }
    #[doc(hidden)]
    pub fn take_actions(&self) -> Vec<Action> {
        let orders = self.sample.iter().flat_map(|desk| desk.orders());
        orders.filter_map(|order| match serde_json::from_value(order) {
            Ok(Order::Do(action)) => Some(action),
            _ => None,
        }).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn everything_comes_over_the_desk_as_it_was() {
        let folder = tempfile::tempdir().unwrap();
        let settings = toolbox_native::settings::Settings::load(&folder.path().join("config.json"), crate::ID).unwrap();
        let desk = Desk::new(crate::ID, 9, Arc::new(|| ()));
        let seat = desk.seat();
        let screen = Screen::new(desk, settings.clone());
        assert_eq!((screen.game, &*screen.view(), screen.windows(), screen.in_game()), (9, &View::default(), Windows::default(), false));
        let thing = Thing { place: "weapon".into(), name: "x".into(), here: true };
        let preset = Preset {
            name: "tank".into(),
            scope: Scope::Shared,
            parts: [true, false, true, true, true, true, true],
            matches: [None, Some(true), Some(false), None, None, None, None],
            equip: Some(vec![thing]),
            card_preset: Some(-1),
            ..Preset::default()
        };
        let view = View {
            number: 4,
            character: Some("Me".into()),
            presets: vec![preset],
            report: Some(Report { number: 2, text: "«»".into(), level: Level::Error }),
            ..View::default()
        };
        let windows = Windows { bar: true, edit: (1, "tank".into()), ..Windows::default() };
        seat.show(shown(&view, &windows, true));
        assert_eq!((&*screen.view(), screen.windows(), screen.in_game()), (&view, windows, true));
        assert!(Arc::ptr_eq(&screen.view(), &screen.view()), "It is read only once");
        // A newer mod may show more, an older one less.
        seat.show(json!({"view":{"busy":true,"new":1},"windows":{"manager":true}}));
        assert!(screen.view().busy && screen.windows().manager && !screen.in_game());

        let actions = [
            Action::Apply("a".into(), Source::Bar),
            Action::Set("gui.iconSize".into(), json!(1.5)),
            Action::AddIcon { name: "n".into(), svg: "s".into(), tint: true, preset: None },
            Action::Export(None, "C:/x".into()),
            Action::NewBar,
        ];
        let sample = Screen::sample(settings, view.clone());
        actions.iter().for_each(|action| sample.send(action.clone()));
        sample.manager_seen(true);
        assert_eq!(sample.take_actions(), actions);
        sample.show(view);
        assert_eq!((sample.view().number, sample.windows().bar), (2, true));
    }
}
