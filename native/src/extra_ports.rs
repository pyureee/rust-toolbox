//! Starts the mods that are part of the app. The others are downloads: `crate::plugins`.
use crate::{
    chat::Chat,
    ports::{Millis, Port, Services},
    runtime::{Owner, Runtime},
};
use anyhow::Result;
use std::{path::Path, sync::Arc};
use toolbox_core::Dispatch;

pub(crate) fn install(
    id: &str,
    root: &Path,
    runtime: &mut Runtime,
    owner: &Owner,
    dispatch: &mut Dispatch,
    chat: Arc<Chat>,
    clock: Millis,
    services: &Services,
) -> Result<Port> {
    match id {
        "ping-remover-legacy" => crate::prediction::app::install(root, runtime, owner, dispatch, chat, clock, services),
        "external-interface" => crate::external::install(runtime, owner, dispatch, chat, services),
        "ping" => crate::ping::install(root, runtime, owner, dispatch, chat, clock, services),
        "library" => {
            let library = crate::library_state::Library::install(runtime, owner, dispatch, clock)?;
            let saved = library.clone();
            let restored = library.clone();
            *services.library.lock().unwrap() = Some(library);
            let state = services.library.clone();
            Ok(Port {
                cleanup: Some(Arc::new(move || {
                    *state.lock().unwrap() = None;
                })),
                save_state: Some(Arc::new(move || saved.export_state())),
                restore_state: Some(Arc::new(move |value| restored.import_state(&value))),
                ..Port::new(owner)
            })
        }
        "bugfix" => crate::bugfix::install(runtime, owner, dispatch, services),
        // Only there for Tera Guide.
        "tera-guide-core" => Ok(Port::new(owner)),
        _ => anyhow::bail!("No native port for {id}"),
    }
}
