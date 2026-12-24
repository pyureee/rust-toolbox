//! No More Inventory Lag: the game doesn't refresh the inventory during a fight.
use anyhow::{Context, Result};
use std::{path::Path, sync::Arc};
use toolbox_plugin::{
    chat::Chat,
    ports::{Millis, Port, Services},
    runtime::{Owner, Runtime},
    Dispatch, HookFilter, HookOptions, RawHookOutcome,
};

fn install(
    _root: &Path,
    runtime: &mut Runtime,
    owner: &Owner,
    dispatch: &mut Dispatch,
    _chat: Arc<Chat>,
    _clock: Millis,
    services: &Services,
) -> Result<Port> {
    let model = services
        .model
        .clone()
        .context("Inventory Lag requires native game state")?;
    for name in ["C_SHOW_ITEMLIST", "S_INVEN_USERDATA", "S_ITEMLIST"] {
        let model = model.clone();
        runtime.hook_raw(
            owner,
            dispatch,
            name,
            HookOptions {
                order: 10_000_000_000.0,
                filter: HookFilter {
                    fake: None,
                    ..Default::default()
                },
                once: false,
            },
            move |_, _, _, _, _, _| {
                if model.me.in_combat() {
                    RawHookOutcome::Silenced
                } else {
                    RawHookOutcome::Allowed
                }
            },
        )?;
    }
    Ok(Port::new(owner))
}
toolbox_plugin::export!("nomoreinventorylag-master", toolbox_plugin_nomoreinventorylag_master, install);
