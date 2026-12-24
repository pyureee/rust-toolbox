//! No More Motes: motes on the ground never appear. Mystics can hide theirs too.
use anyhow::Result;
use serde_json::Value;
use std::{path::Path, sync::Arc};
use toolbox_plugin::{
    chat::Chat,
    ports::{Millis, Port, Services},
    runtime::{Owner, Runtime},
    Dispatch, FieldValue, HookOptions, ParsedHookOutcome,
};

const ID: &str = "no-more-motes";

fn install(
    _root: &Path,
    runtime: &mut Runtime,
    owner: &Owner,
    dispatch: &mut Dispatch,
    chat: Arc<Chat>,
    _clock: Millis,
    services: &Services,
) -> Result<Port> {
    let prefix = services.label(ID, "nmm");
    let settings = services.settings.get(ID)?;

    let gate = settings.clone();
    runtime.hook_parsed(owner, dispatch, "S_SPAWN_DROPITEM", 9, HookOptions::default(), move |_, event, _, _| {
        let hidden = gate.enabled("enabled")
            && match event.get("item").and_then(FieldValue::as_u64) {
                Some(8001 | 8002) => true,
                Some(8008..=8023) => gate.enabled("mysticMode"),
                _ => false,
            };
        if hidden { ParsedHookOutcome::Silenced } else { ParsedHookOutcome::Pass }
    })?;
    let switch = settings.clone();
    runtime.register_command(owner, &["nmm"], move |_, dispatch, args| {
        let word = args.first().map_or("", String::as_str);
        if word.is_empty() {
            let on = switch.toggle("enabled", true)?;
            chat.message(dispatch, Some(&prefix), if on { " enabled" } else { " disabled" })?;
        }
        if word == "mystic" {
            let on = switch.toggle("mysticMode", false)?;
            chat.message(dispatch, Some(&prefix), if on { "Mystic Mode enabled" } else { "Mystic Mode disabled" })?;
        }
        Ok(Value::Null)
    })?;
    // The Mystic switch is only saved here.
    Ok(Port { settings: Some(settings), save: true, ..Port::new(owner) })
}
toolbox_plugin::export!("no-more-motes", toolbox_plugin_no_more_motes, install);
