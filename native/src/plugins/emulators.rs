//! What only the app can do for Emulator Swapper: show it a login before any mod sees it, and
//! swap Ping Remover and NGSP. No other mod gets this.
use crate::{
    chat::Chat,
    emulator_swapper::{ID, LOGIN, NGSP, PING_REMOVER, SWAP},
    ports::Services,
    profile::Module,
    runtime::{Owner, Runtime},
    settings::Bank,
};
use anyhow::{bail, Result};
use serde_json::json;
use std::{
    path::{Path, PathBuf},
    sync::{atomic::Ordering, Arc},
};
use toolbox_core::Dispatch;
use toolbox_plugin::{
    api,
    host::{connection, guarded},
};

/// Whether a mod is on after `emulator` was turned on. The two are never on together.
pub(crate) fn is_on(module: &Module, emulator: Option<&str>) -> bool {
    match emulator {
        Some(emulator) if matches!(module.id.as_str(), PING_REMOVER | NGSP) => module.id == emulator,
        _ => module.enabled,
    }
}

/// The emulator that can't be on together with `id`, if that is one.
pub(crate) fn other(id: &str) -> Option<&'static str> {
    match id {
        NGSP => Some(PING_REMOVER),
        PING_REMOVER => Some(NGSP),
        _ => None,
    }
}

/// The chat for Emulator Swapper, which can [`SWAP`] as well.
pub(super) struct Swapper {
    root: PathBuf,
    bank: Arc<Bank>,
    chat: Arc<Chat>,
    client_id: u64,
}
impl Swapper {
    pub(super) fn new(root: &Path, chat: Arc<Chat>, services: &Services) -> Self {
        Self {
            root: root.to_owned(),
            bank: services.settings.clone(),
            chat,
            client_id: services.client.as_ref().map_or(0, |client| client.client_id),
        }
    }
    /// Returns whether another one was on before.
    fn turn_on(&self, dispatch: &mut Dispatch, emulator: &str) -> Result<bool> {
        let (emulator, other) = match emulator {
            NGSP => (NGSP, PING_REMOVER),
            PING_REMOVER => (PING_REMOVER, NGSP),
            _ => bail!("{emulator} is no emulator"),
        };
        let swapped = self.chat.control("unload", other, dispatch)?;
        // Ping Remover must not go on with what an earlier character was doing.
        self.bank
            .number(&format!("pr-forget-char:{}", self.client_id))
            .fetch_add(1, Ordering::AcqRel);
        let loaded = self
            .switch_on(emulator)
            .and_then(|()| self.chat.control("load", emulator, dispatch));
        if let Err(error) = loaded {
            // Rather the wrong emulator than none.
            if swapped {
                self.chat.control("load", other, dispatch)?;
            }
            return Err(error);
        }
        Ok(self.bank.set_emulator(emulator) || swapped)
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
        let mut saved = match crate::frontend::Controller::read_separate_mod_config(&path) {
            Ok(saved) => saved,
            Err(error)
                if error
                    .downcast_ref::<std::io::Error>()
                    .is_some_and(|io| io.kind() == std::io::ErrorKind::NotFound) =>
            {
                // Missing config defaults to enabled inside Ping Remover.
                return Ok(());
            }
            Err(error) => return Err(error),
        };
        if saved["enabled"] == false {
            saved["enabled"] = json!(true);
            crate::desktop::write_json(&path, &saved)?;
            self.bank.bump_mod_config(emulator);
        }
        Ok(())
    }
}
impl api::Chat for Swapper {
    fn message(&self, dispatch: &mut api::Dispatch, prefix: Option<&str>, message: &str) -> Result<()> {
        api::Chat::message(&*self.chat, dispatch, prefix, message)
    }
    fn log(&self, message: &str) {
        self.chat.log(message);
    }
    fn log_with_level(&self, level: api::Level, message: &str) {
        self.chat.log_with_level(level, message);
    }
    fn control(&self, action: &str, name: &str, dispatch: &mut api::Dispatch) -> Result<bool> {
        if action == SWAP {
            return guarded(|| self.turn_on(connection(dispatch), name));
        }
        api::Chat::control(&*self.chat, action, name, dispatch)
    }
}

/// Shows the mod every login first, until it is unloaded. It has started by now, so nothing is
/// left of this if it can't.
pub(super) fn show_logins(runtime: &mut Runtime, owner: &Owner, dispatch: &mut Dispatch) -> Result<()> {
    runtime.on(owner, &format!("toolbox.before_unload.{ID}"), false, |_, dispatch, _| {
        dispatch.clear_first();
        Ok(())
    })?;
    let events = runtime.clone();
    dispatch.set_first(
        "S_LOGIN",
        Arc::new(move |dispatch, packet| events.clone().emit(dispatch, LOGIN, &json!(packet))),
    )
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_swapper_knows_the_same_classes() {
        assert_eq!(crate::emulator_swapper::CLASSES, crate::battle::state::CLASSES);
    }
}
