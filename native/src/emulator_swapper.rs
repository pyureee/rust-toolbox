//! Emulator Swapper: turns on Ping Remover or NGSP, whichever was picked for the class that
//! logs in, and turns the other one off.
use crate::{
    chat::Chat,
    ports::{Port, Services},
    prediction::app::SessionCache,
    profile::Module,
    runtime::{Owner, Runtime},
    settings::{Bank, Settings},
};
use anyhow::{Context, Result};
use serde_json::{json, Value};
use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};
use toolbox_core::{Dispatch, FieldValue};

pub use crate::battle::state::CLASSES;

pub const ID: &str = "emulator-swapper";
pub const PING_REMOVER: &str = "ping-remover-legacy";
pub const NGSP: &str = "ngsp_100";

/// The settings a fresh install starts with.
pub(crate) const SETTINGS: &str =
    include_str!("../../release/modules/emulator-swapper/config.json");

pub(crate) fn defaults() -> Value {
    serde_json::from_str(SETTINGS).expect("Compiled settings")
}

/// The emulator a class uses. That is Ping Remover, unless NGSP was picked for it.
pub fn picked(settings: &Value, class: &str) -> &'static str {
    if settings["classes"][class] == NGSP {
        NGSP
    } else {
        PING_REMOVER
    }
}

fn other(emulator: &str) -> &'static str {
    if emulator == NGSP {
        PING_REMOVER
    } else {
        NGSP
    }
}

/// Whether a mod is on after `emulator` was turned on. The two are never on together.
pub(crate) fn is_on(module: &Module, emulator: Option<&str>) -> bool {
    match emulator {
        Some(emulator) if matches!(module.id.as_str(), PING_REMOVER | NGSP) => module.id == emulator,
        _ => module.enabled,
    }
}

struct Swapper {
    root: PathBuf,
    settings: Arc<Settings>,
    bank: Arc<Bank>,
    chat: Arc<Chat>,
    ping_remover: Arc<Mutex<SessionCache>>,
}
impl Swapper {
    /// `packet` is the S_LOGIN that no mod has seen yet, so the emulator that is turned on
    /// here gets everything about the character.
    fn login(&self, dispatch: &mut Dispatch, version: u32, packet: &[u8]) -> Result<()> {
        if !self.settings.enabled("enabled") {
            return Ok(());
        }
        let login = dispatch.parse_packet("S_LOGIN", Some(version), packet)?;
        let template = login
            .get("templateId")
            .and_then(FieldValue::as_u64)
            .context("The class of this character is unknown")?;
        let Some(class) = template.checked_sub(10101).and_then(|id| CLASSES.get(id as usize % 100)) else {
            return Ok(());
        };
        let emulator = picked(&self.settings.data_shared(), class);
        self.turn_on(dispatch, emulator)
            .with_context(|| format!("Could not swap the emulator for this {class}"))
    }
    fn turn_on(&self, dispatch: &mut Dispatch, emulator: &'static str) -> Result<()> {
        let swapped = self.chat.control("unload", other(emulator), dispatch)?;
        // Ping Remover must not go on with what an earlier character was doing.
        self.ping_remover.lock().unwrap().forget_character();
        let loaded = self
            .switch_on(emulator)
            .and_then(|()| self.chat.control("load", emulator, dispatch));
        if let Err(error) = loaded {
            // Rather the wrong emulator than none.
            if swapped {
                self.chat.control("load", other(emulator), dispatch)?;
            }
            return Err(error);
        }
        if self.bank.set_emulator(emulator) || swapped {
            let name = if emulator == NGSP { "NGSP" } else { "Ping Remover" };
            self.chat.log(&format!("[Emulator Swapper] {name} is on for this character"));
        }
        Ok(())
    }
    /// Turns on the switch that an emulator keeps in its own settings, as My Mods does.
    fn switch_on(&self, emulator: &str) -> Result<()> {
        if emulator == NGSP {
            let settings = self.bank.get(emulator)?;
            if !settings.enabled("enabled") {
                settings.change("enabled", json!(true), true)?;
            }
            return Ok(());
        }
        // Ping Remover reads its file by itself.
        let path = crate::desktop::settings_path(&self.root, emulator)?;
        let mut saved = crate::frontend::Controller::read_separate_mod_config(&path)?;
        if saved["enabled"] == false {
            saved["enabled"] = json!(true);
            crate::desktop::write_json(&path, &saved)?;
            self.bank.bump_mod_config(emulator);
        }
        Ok(())
    }
}

pub(crate) fn install(
    root: &Path,
    runtime: &mut Runtime,
    owner: &Owner,
    dispatch: &mut Dispatch,
    chat: Arc<Chat>,
    services: &Services,
) -> Result<Port> {
    let version = services
        .library
        .lock()
        .unwrap()
        .as_ref()
        .context("Emulator Swapper requires Library")?
        .packet
        .get("S_LOGIN", None)?;
    let swapper = Swapper {
        root: root.to_owned(),
        settings: services.settings.get(ID)?,
        bank: services.settings.clone(),
        chat,
        ping_remover: services.pr_cache.clone(),
    };
    let errors = runtime.clone();
    dispatch.set_first(
        "S_LOGIN",
        Arc::new(move |dispatch, packet| {
            if let Err(error) = swapper.login(dispatch, version, packet) {
                errors.record_error(format!("[Emulator Swapper] {error:#}"));
            }
        }),
    )?;
    runtime.on(owner, &format!("toolbox.before_unload.{ID}"), false, |_, dispatch, _| {
        dispatch.clear_first();
        Ok(())
    })?;
    Ok(Port {
        owner: owner.clone(),
        settings: None,
        save: false,
        cleanup: None,
        poll: None,
        save_state: None,
        restore_state: None,
    })
}
