use crate::{picked, CLASSES, ID, LOGIN, NGSP, SWAP};
use anyhow::{Context, Result};
use serde_json::Value;
use std::{path::Path, sync::Arc};
use toolbox_plugin::{
    chat::Chat,
    ports::{Millis, Port, Services},
    runtime::{Owner, Runtime},
    settings::Settings,
    Dispatch, FieldValue,
};

struct Swapper {
    settings: Arc<Settings>,
    chat: Arc<Chat>,
}
impl Swapper {
    /// `packet` is the S_LOGIN that no mod has seen yet, so the emulator that is turned on
    /// here gets everything about the character.
    fn login(&self, dispatch: &mut Dispatch, version: u32, packet: &Value) -> Result<()> {
        if !self.settings.enabled("enabled") {
            return Ok(());
        }
        let packet: Vec<u8> = serde_json::from_value(packet.clone())?;
        let login = dispatch.parse_packet("S_LOGIN", Some(version), &packet)?;
        let template = login
            .get("templateId")
            .and_then(FieldValue::as_u64)
            .context("The class of this character is unknown")?;
        let Some(class) = template.checked_sub(10101).and_then(|id| CLASSES.get(id as usize % 100)) else {
            return Ok(());
        };
        let emulator = picked(&self.settings.data_shared(), class);
        let swapped = self
            .chat
            .control(SWAP, emulator, dispatch)
            .with_context(|| format!("Could not swap the emulator for this {class}"))?;
        if swapped {
            let name = if emulator == NGSP { "NGSP" } else { "Ping Remover" };
            self.chat.log(&format!("[Emulator Swapper] {name} is on for this character"));
        }
        Ok(())
    }
}

pub(crate) fn install(
    _root: &Path,
    runtime: &mut Runtime,
    owner: &Owner,
    _dispatch: &mut Dispatch,
    chat: Arc<Chat>,
    _clock: Millis,
    services: &Services,
) -> Result<Port> {
    let version = (services.library)()
        .context("Emulator Swapper requires Library")?
        .packet_version("S_LOGIN", None)?;
    let swapper = Swapper { settings: services.settings.get(ID)?, chat };
    runtime.on(owner, LOGIN, false, move |runtime, dispatch, packet| {
        if let Err(error) = swapper.login(dispatch, version, packet) {
            runtime.record_error(format!("[Emulator Swapper] {error:#}"));
        }
        Ok(())
    })?;
    Ok(Port::new(owner))
}
