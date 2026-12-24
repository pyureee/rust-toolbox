//! Warrior Edge UI, by Snug: the Warrior's edge in a small window over the game.
//!
//! The engine listens to the game and to `edgeui`. The app draws the window from the `Screen`.
#[cfg(feature = "mod")]
mod engine;

use anyhow::Result;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    },
    time::SystemTime,
};
use toolbox_plugin::{api, desk::Desk, settings::Settings};

pub const ID: &str = "warrior-edge-ui";
pub const SETTINGS: &str = include_str!("../../../release/modules/warrior-edge-ui/config.json");
/// The pictures around the number that come with the mod.
pub const LAURELS: [(&str, &[u8]); 7] = [
    ("champ", include_bytes!("../../../release/modules/warrior-edge-ui/ui/champ.png")),
    ("diamond", include_bytes!("../../../release/modules/warrior-edge-ui/ui/diamond.png")),
    ("gold", include_bytes!("../../../release/modules/warrior-edge-ui/ui/gold.png")),
    ("silver", include_bytes!("../../../release/modules/warrior-edge-ui/ui/silver.png")),
    ("bronze", include_bytes!("../../../release/modules/warrior-edge-ui/ui/bronze.png")),
    ("none", include_bytes!("../../../release/modules/warrior-edge-ui/ui/none.png")),
    ("custom", include_bytes!("../../../release/modules/warrior-edge-ui/ui/custom.png")),
];

pub fn defaults() -> Value {
    json!({"windowPos":[0,0],"laurel":"diamond","scale":0.75})
}

/// What the window shows right now.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Now {
    pub open: bool,
    pub edge: u32,
}
/// What the mod puts on the desk.
#[derive(Clone, Copy, Default, Serialize, Deserialize)]
#[serde(default)]
struct Shown {
    open: bool,
    edge: u32,
    /// How often the window was opened.
    times: u64,
}
/// What the window tells the mod.
#[derive(Serialize, Deserialize)]
enum Order {
    /// The player closed the window that was opened as this one.
    Closed(u64),
}

/// The window's end of the desk.
pub struct Screen {
    /// Its bell rings whenever `now` or a setting changes.
    pub desk: Arc<Desk>,
    settings: Arc<Settings>,
    folder: PathBuf,
    /// The game's process, or 0 if there is none.
    pub game: u32,
    /// The last window that was closed. The mod may not know it yet.
    closed: AtomicU64,
    /// The other end, if there is no mod.
    sample: Option<Arc<dyn api::Desk>>,
}
impl Screen {
    /// `root` is the install folder.
    pub fn new(desk: Arc<Desk>, settings: Arc<Settings>, root: &Path) -> Arc<Self> {
        Arc::new(Self::over(desk, settings, root))
    }
    fn over(desk: Arc<Desk>, settings: Arc<Settings>, root: &Path) -> Self {
        Self {
            game: desk.game as u32,
            desk,
            settings,
            folder: picture_folder(&root.join("modules")),
            closed: AtomicU64::new(0),
            sample: None,
        }
    }
    fn shown(&self) -> Shown {
        Shown::deserialize(&*self.desk.view()).unwrap_or_default()
    }
    pub fn now(&self) -> Now {
        let shown = self.shown();
        Now { open: shown.open && shown.times != self.closed.load(Ordering::Acquire), edge: shown.edge }
    }
    pub fn scale(&self) -> f64 {
        self.settings.data_shared()["scale"].as_f64().filter(|scale| *scale > 0.).unwrap_or(0.75).min(20.)
    }
    pub fn laurel(&self) -> String {
        self.settings.data_shared()["laurel"].as_str().unwrap_or("diamond").to_owned()
    }
    /// In desktop pixels, like Windows counts them.
    pub fn place(&self) -> (i32, i32) {
        let data = self.settings.data_shared();
        let at = |index: usize| data["windowPos"][index].as_f64().unwrap_or(0.) as i32;
        (at(0), at(1))
    }
    pub fn set_place(&self, place: (i32, i32)) -> Result<()> {
        if self.place() == place {
            return Ok(());
        }
        self.settings.change("windowPos", json!([place.0, place.1]), true)
    }
    pub fn picture(&self, name: &str) -> Option<Vec<u8>> {
        picture(&self.folder, name)
    }
    /// Different after the player saved a new picture.
    pub fn picture_date(&self, name: &str) -> Option<SystemTime> {
        picture_date(&self.folder, name)
    }
    /// The window was closed.
    pub fn closed(&self) {
        let times = self.shown().times;
        self.closed.store(times, Ordering::Release);
        self.desk.send(json!(Order::Closed(times)));
    }
    /// A screen without a game, for tests and pictures.
    #[doc(hidden)]
    pub fn sample(settings: Arc<Settings>, root: &Path, edge: u32) -> Arc<Self> {
        let desk = Desk::new(ID, 0, Arc::new(|| ()));
        let screen = Arc::new(Self { sample: Some(desk.seat()), ..Self::over(desk, settings, root) });
        screen.set_edge(edge);
        screen
    }
    #[doc(hidden)]
    pub fn set_edge(&self, edge: u32) {
        if let Some(desk) = &self.sample {
            desk.show(json!(Shown { open: true, edge, times: 1 }));
        }
    }
}
/// Where the pictures are, in the folder with the settings of all mods.
pub fn picture_folder(modules: &Path) -> PathBuf {
    modules.join(ID).join("ui")
}
/// The player's own file, or the one that comes with the mod.
pub fn picture(folder: &Path, name: &str) -> Option<Vec<u8>> {
    let shipped = LAURELS.iter().find(|(laurel, _)| *laurel == name);
    read(&folder.join(format!("{name}.png"))).or_else(|| Some(shipped?.1.to_vec()))
}
pub fn picture_date(folder: &Path, name: &str) -> Option<SystemTime> {
    std::fs::metadata(folder.join(format!("{name}.png"))).ok()?.modified().ok()
}
/// Updates bring only the program, so the folder for the player's own pictures may not be there yet.
/// Returns the file that explains how to change them.
pub fn explain_pictures(folder: &Path) -> PathBuf {
    let help = folder.join("HOW TO CHANGE THE PICTURE.txt");
    if !help.exists() && std::fs::create_dir_all(folder).is_ok() {
        let _ = std::fs::write(&help, include_str!("../../../release/modules/warrior-edge-ui/ui/HOW TO CHANGE THE PICTURE.txt"));
    }
    help
}
fn read(path: &Path) -> Option<Vec<u8>> {
    let bytes = std::fs::read(path).ok()?;
    bytes.starts_with(b"\x89PNG").then_some(bytes)
}

#[cfg(feature = "mod")]
toolbox_plugin::export!("warrior-edge-ui", toolbox_plugin_warrior_edge_ui, engine::install);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_closed_window_is_gone_at_once_and_can_be_opened_again() {
        let root = tempfile::tempdir().unwrap();
        let settings = toolbox_native::settings::Settings::load(&root.path().join("config.json"), ID).unwrap();
        let desk = Desk::new(ID, 9, Arc::new(|| ()));
        let seat = desk.seat();
        let screen = Screen::new(desk, settings.clone(), root.path());
        assert_eq!((screen.game, screen.now()), (9, Now::default()));
        seat.show(json!(Shown { open: true, edge: 3, times: 1 }));
        assert_eq!(screen.now(), Now { open: true, edge: 3 });
        screen.closed();
        assert_eq!((screen.now().open, seat.orders()), (false, vec![json!({"Closed":1})]));
        // The mod hasn't heard of it, and the next number comes.
        seat.show(json!(Shown { open: true, edge: 4, times: 1 }));
        assert!(!screen.now().open);
        seat.show(json!(Shown { open: true, edge: 0, times: 2 }));
        assert!(screen.now().open);
        assert_eq!(Screen::sample(settings, root.path(), 7).now(), Now { open: true, edge: 7 });
    }

    #[test]
    fn the_picture_folder_explains_itself_and_keeps_the_players_files() {
        let root = std::env::temp_dir().join(format!("toolbox-edge-help-{}", std::process::id()));
        let (folder, help) = (root.join("ui"), root.join("ui/HOW TO CHANGE THE PICTURE.txt"));
        super::explain_pictures(&folder);
        assert!(std::fs::read_to_string(&help).unwrap().contains("custom.png"));
        std::fs::write(&help, "mine").unwrap();
        super::explain_pictures(&folder);
        assert_eq!(std::fs::read_to_string(&help).unwrap(), "mine");
        std::fs::remove_dir_all(root).unwrap();
    }
}
