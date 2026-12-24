//! Warrior Edge UI, by Snug: the Warrior's edge in a small window over the game.
//!
//! This half listens to the game and to `edgeui`. The app draws the window from the `Screen`.
use crate::{
    chat::Chat,
    js_number,
    ports::{Port, Services},
    runtime::{Owner, Runtime},
    screens::Bell,
    settings::Settings,
};
use anyhow::{Context, Result};
use serde_json::{json, Value};
use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::SystemTime,
};
use toolbox_core::{Dispatch, FieldValue, HookOptions};

pub const ID: &str = "warrior-edge-ui";
pub const SETTINGS: &str = include_str!("../../release/modules/warrior-edge-ui/config.json");
/// The pictures around the number that come with the mod.
const LAURELS: [(&str, &[u8]); 7] = [
    ("champ", include_bytes!("../../release/modules/warrior-edge-ui/ui/champ.png")),
    ("diamond", include_bytes!("../../release/modules/warrior-edge-ui/ui/diamond.png")),
    ("gold", include_bytes!("../../release/modules/warrior-edge-ui/ui/gold.png")),
    ("silver", include_bytes!("../../release/modules/warrior-edge-ui/ui/silver.png")),
    ("bronze", include_bytes!("../../release/modules/warrior-edge-ui/ui/bronze.png")),
    ("none", include_bytes!("../../release/modules/warrior-edge-ui/ui/none.png")),
    ("custom", include_bytes!("../../release/modules/warrior-edge-ui/ui/custom.png")),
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
pub struct Screen {
    now: Mutex<Now>,
    settings: Arc<Settings>,
    folder: PathBuf,
    /// The game's process, or 0 if there is none.
    pub game: u32,
    /// Rings for the window whenever `now` or a setting changes.
    pub bell: Bell,
}
impl Screen {
    pub fn now(&self) -> Now {
        *self.now.lock().unwrap()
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
        self.now.lock().unwrap().open = false;
    }
    /// A screen without a game, for tests and pictures.
    #[doc(hidden)]
    pub fn sample(root: &Path, edge: u32) -> Result<Arc<Self>> {
        let folder = root.join("modules").join(ID);
        Ok(Arc::new(Self {
            now: Mutex::new(Now { open: true, edge }),
            settings: Settings::load(&folder.join("config.json"), ID)?,
            folder: folder.join("ui"),
            game: 0,
            bell: Bell::default(),
        }))
    }
    #[doc(hidden)]
    pub fn set_edge(&self, edge: u32) {
        self.now.lock().unwrap().edge = edge;
        self.bell.ring();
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
        let _ = std::fs::write(&help, include_str!("../../release/modules/warrior-edge-ui/ui/HOW TO CHANGE THE PICTURE.txt"));
    }
    help
}
fn read(path: &Path) -> Option<Vec<u8>> {
    let bytes = std::fs::read(path).ok()?;
    bytes.starts_with(b"\x89PNG").then_some(bytes)
}

struct Mod {
    screen: Arc<Screen>,
    chat: Arc<Chat>,
    prefix: String,
    owner: Owner,
    bank: Arc<crate::settings::Bank>,
}
impl Mod {
    fn open(self: &Arc<Self>, runtime: &mut Runtime) -> Result<()> {
        *self.screen.now.lock().unwrap() = Now { open: true, edge: 0 };
        self.bank.wake_windows();
        let this = self.clone();
        runtime.timer(&self.owner, 500, None, move |_, dispatch, _| {
            let scale = this.screen.settings.data_shared()["scale"].clone();
            if this.screen.now().open { this.resize(dispatch, js_number::number(&scale)) } else { Ok(()) }
        })?;
        Ok(())
    }
    fn close(&self) {
        self.screen.closed();
        self.screen.bell.ring();
        self.bank.wake_windows();
    }
    fn resize(&self, dispatch: &mut Dispatch, scale: f64) -> Result<()> {
        if scale > 0. && scale.is_finite() {
            self.screen.settings.change("scale", json!(scale), true)?;
            self.screen.bell.ring();
        }
        self.say(dispatch, &format!("scale set to {}", js_number::display(scale)))
    }
    fn say(&self, dispatch: &mut Dispatch, text: &str) -> Result<()> {
        self.chat.message(dispatch, Some(&self.prefix), text)?;
        Ok(())
    }
    fn command(self: &Arc<Self>, runtime: &mut Runtime, dispatch: &mut Dispatch, args: &[String]) -> Result<()> {
        let word = args.first().map(String::as_str);
        let value = args.get(1).map(String::as_str).unwrap_or("");
        if !self.screen.now().open {
            if matches!(word, None | Some("open" | "gui" | "ui")) {
                if !self.bank.has_windows() {
                    return self.say(dispatch, "needs the Toolbox window");
                }
                self.open(runtime)?;
            }
            return Ok(());
        }
        match word {
            Some("laurel") if LAURELS.iter().any(|(name, _)| *name == value) => {
                self.screen.settings.change("laurel", json!(value), true)?;
                self.screen.bell.ring();
                self.say(dispatch, &format!("laurel set to {value}"))
            }
            Some("scale") => self.resize(dispatch, parse_float(value)),
            _ => Ok(()),
        }
    }
}
/// The number at the start of the text, like JavaScript's `parseFloat`.
fn parse_float(text: &str) -> f64 {
    let text = text.trim_start();
    (1..=text.len())
        .rev()
        .filter(|end| text.is_char_boundary(*end))
        .map(|end| &text[..end])
        .filter(|part| part.bytes().all(|byte| byte.is_ascii_digit() || b"+-.eE".contains(&byte)))
        .find_map(|part| part.parse().ok())
        .unwrap_or(f64::NAN)
}

pub(crate) fn install(
    root: &Path,
    runtime: &mut Runtime,
    owner: &Owner,
    dispatch: &mut Dispatch,
    chat: Arc<Chat>,
    services: &Services,
) -> Result<Port> {
    let model = services.model.clone().context("Warrior Edge UI requires native game state")?;
    let settings = services.settings.get(ID)?;
    let screen = Arc::new(Screen {
        now: Mutex::default(),
        settings: settings.clone(),
        folder: picture_folder(&root.join("modules")),
        game: services.client.as_ref().map_or(0, |client| client.game_pid),
        bell: Bell::default(),
    });
    explain_pictures(&screen.folder);
    services.settings.edge_screens.add(&screen);
    let this = Arc::new(Mod {
        screen,
        chat,
        prefix: services.label(ID, ID),
        owner: owner.clone(),
        bank: services.settings.clone(),
    });

    let (edge, me) = (this.clone(), model.me.clone());
    runtime.on(owner, "game.enter_game", false, move |runtime, dispatch, _| {
        if me.snapshot()["class"] == "warrior" && !edge.screen.now().open && edge.bank.has_windows() {
            return edge.command(runtime, dispatch, &[]);
        }
        Ok(())
    })?;
    let edge = this.clone();
    runtime.on(owner, "game.leave_game", false, move |_, _, _| {
        edge.close();
        Ok(())
    })?;

    let edge = this.clone();
    let version = if dispatch.major_patch_version >= 93 { 14 } else { 13 };
    runtime.hook_parsed_readonly(owner, dispatch, "S_PLAYER_STAT_UPDATE", version, HookOptions::default(), move |_, event, _, _| {
        let now = event.get("edge").and_then(FieldValue::as_u64).unwrap_or(0) as u32;
        let changed = {
            let mut shown = edge.screen.now.lock().unwrap();
            shown.open && std::mem::replace(&mut shown.edge, now) != now
        };
        if changed {
            edge.screen.bell.ring();
        }
        None
    })?;

    let edge = this.clone();
    runtime.register_command(owner, &["edgeui"], move |runtime, dispatch, args| {
        edge.command(runtime, dispatch, args)?;
        Ok(Value::Null)
    })?;
    Ok(Port {
        owner: owner.clone(),
        settings: Some(settings),
        save: false,
        cleanup: Some(Arc::new(move || this.close())),
        poll: None,
        save_state: None,
        restore_state: None,
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn numbers_are_read_like_parse_float() {
        for (text, number) in [("0.75", 0.75), (" 1.5x", 1.5), ("2", 2.), (".5", 0.5), ("1e", 1.), ("-3", -3.)] {
            assert_eq!(super::parse_float(text), number, "{text}");
        }
        for text in ["", "abc", "infinity", "nan"] {
            assert!(super::parse_float(text).is_nan(), "{text}");
        }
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
