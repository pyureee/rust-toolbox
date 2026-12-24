//! `ngsp debug` and `ngsp save`: the last skills, what the server sent and what NGSP did.
use super::{integer, options, record::{packet_line, time_string, valid_name}, stays_in_place, vector_close, Ngsp, Packet};
use anyhow::{Context, Result};
use serde_json::Value;
use std::{
    collections::VecDeque,
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
};
use toolbox_plugin::{game_model::value, Dispatch};

/// A few minutes of fighting.
const LINES: usize = 4000;

struct State {
    lines: VecDeque<(u64, String, String)>,
    hooks: Vec<u64>,
}

pub(super) struct Log {
    folder: PathBuf,
    on: AtomicBool,
    state: Mutex<State>,
}

impl Log {
    pub(super) fn new(folder: PathBuf) -> Self {
        Self {
            folder,
            on: AtomicBool::new(false),
            state: Mutex::new(State {
                lines: VecDeque::new(),
                hooks: Vec::new(),
            }),
        }
    }

    fn add(&self, now: u64, category: &str, text: String) {
        let mut state = self.state.lock().unwrap();
        if state.lines.len() == LINES {
            state.lines.pop_front();
        }
        state.lines.push_back((now, category.into(), text));
    }
}

impl Ngsp {
    /// Writes down what NGSP did. The text is only made while recording.
    pub(super) fn note(&self, text: impl FnOnce() -> String) {
        if self.log.on.load(Ordering::Relaxed) {
            self.log.add((self.clock)(), "NGSP", text());
        }
    }

    /// The character and settings that decide how a skill is played.
    pub(super) fn note_character(&self) {
        self.note(|| {
            let mut buffs = self.model.me.abnormality_ids();
            buffs.sort_unstable();
            let (ping, jitter) = self.ping.values();
            format!(
                "character template:{} class:{} attackSpeed:{} attackSpeedBonus:{} ping:{ping:.0} jitter:{jitter:.0} buffs:{buffs:?} settings:{}",
                self.library.template_id(),
                self.library.job(),
                self.library.player_number("attackSpeed"),
                self.library.player_number("attackSpeedBonus"),
                self.settings.data_shared()
            )
        });
    }

    /// Starts or stops recording. Nothing listens to the game's packets while it is off.
    pub(super) fn toggle_log(self: &Arc<Self>, dispatch: &mut Dispatch) -> Result<bool> {
        let on = !self.log.on.load(Ordering::Relaxed);
        self.log.on.store(false, Ordering::Relaxed);
        let hooks = std::mem::take(&mut self.log.state.lock().unwrap().hooks);
        for hook in hooks {
            dispatch.unhook(hook);
        }
        if on {
            self.log.state.lock().unwrap().lines.clear();
            self.listen(dispatch)?;
            self.log.on.store(true, Ordering::Relaxed);
            self.note_character();
        }
        Ok(on)
    }

    fn listen(self: &Arc<Self>, dispatch: &mut Dispatch) -> Result<()> {
        let packets: Vec<Value> =
            serde_json::from_str(include_str!("../../assets/packets.json"))?;
        for spec in packets {
            let name = spec["name"].as_str().context("Packet name")?.to_owned();
            let version = self.library.packet_version(&name, None)?;
            let weak = Arc::downgrade(self);
            let last = Mutex::new(String::new());
            let category = name.clone();
            // Before NGSP changes a packet, so that this is what the server really sent.
            let mut options = options(-100.0, false);
            options.filter.fake = None;
            options.filter.incoming = None;
            let hook = self.runtime.clone().hook_lazy_readonly(
                &self.owner,
                dispatch,
                &name,
                version,
                options,
                move |dispatch, view, fake, _| {
                    let ngsp = weak.upgrade()?;
                    let fields = view.parsed(dispatch).ok()?;
                    if let Some(key) = spec["gameId"].as_str() {
                        if !integer(fields, key).is_some_and(|id| ngsp.library.is_me(id)) {
                            return None;
                        }
                    }
                    let line = packet_line(&category, &spec, fields, fake)?;
                    if spec["cache"] == true {
                        let mut last = last.lock().unwrap();
                        if *last == line {
                            return None;
                        }
                        last.clone_from(&line);
                    }
                    ngsp.log.add((ngsp.clock)(), &category, line);
                    None
                },
            )?;
            self.log.state.lock().unwrap().hooks.push(hook);
        }
        Ok(())
    }

    /// Saves the recording and gives back what to tell the player.
    pub(super) fn save_log(&self, name: &str) -> String {
        let name = match name.trim() {
            "" => (self.clock)().to_string(),
            name => name.to_owned(),
        };
        if !valid_name(&name) {
            return "Use a simple file name, without folders or special characters.".into();
        }
        let state = self.log.state.lock().unwrap();
        if state.lines.len() == 0 {
            return "Nothing is recorded yet. Type ngsp debug to start recording.".into();
        }
        let mut text = String::new();
        for (now, category, line) in state.lines.iter() {
            let time = time_string(*now);
            text += &format!("[NGSP][{time}][{}][{category}] {line}\n", now % 100_000);
        }
        drop(state);
        let saved = std::fs::create_dir_all(&self.log.folder)
            .and_then(|()| std::fs::write(self.log.folder.join(format!("{name}.txt")), text));
        match saved {
            Ok(()) => format!("Saved to modules/ngsp_100/logs/{name}.txt"),
            Err(error) => format!("Could not save the recording: {error}"),
        }
    }
}

/// What differs between the animation NGSP played and the server's own.
pub(super) fn differences(shown: &Value, packet: &Packet) -> String {
    let mut found = Vec::new();
    for key in [
        "templateId",
        "skill",
        "stage",
        "speed",
        "projectileSpeed",
        "effectScale",
        "w",
        "loc",
        "dest",
        "moving",
        "target",
        "animSeq",
    ] {
        let mut real = packet.get(key).map(value).unwrap_or(Value::Null);
        if key == "skill" {
            real = real["id"].take();
        }
        let same = match (shown[key].as_f64(), real.as_f64()) {
            (Some(shown), Some(real)) if key == "w" => (shown - real).abs() <= 0.0002,
            (Some(shown), Some(real)) => (shown - real).abs() <= 0.01,
            _ if key == "dest" => stays_in_place(shown, &real),
            _ if real["x"].is_number() => vector_close(&shown[key], &real),
            _ => shown[key] == real,
        };
        if !same {
            found.push(format!("{key} shown:{} server:{real}", shown[key]));
        }
    }
    found.join(", ")
}

pub(super) const HELP: &str = "Use ngsp on, ngsp off, ngsp status, ngsp ping, ngsp debug (start or stop recording), or ngsp save name.";
