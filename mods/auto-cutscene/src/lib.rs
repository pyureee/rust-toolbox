//! Auto Cutscene: answers every cutscene as if you had pressed skip.
use anyhow::Result;
use serde_json::Value;
use std::{path::Path, sync::Arc};
use toolbox_plugin::{
    chat::Chat,
    ports::{Millis, Port, Services},
    runtime::{Owner, Runtime},
    Dispatch, FieldValue, HookOptions, ParsedHookOutcome,
};

const ID: &str = "auto-cutscene";

fn install(
    _root: &Path,
    runtime: &mut Runtime,
    owner: &Owner,
    dispatch: &mut Dispatch,
    chat: Arc<Chat>,
    _clock: Millis,
    services: &Services,
) -> Result<Port> {
    let prefix = services.label(ID, ID);
    let settings = services.settings.get(ID)?;

    let gate = settings.clone();
    runtime.hook_parsed(owner, dispatch, "S_PLAY_MOVIE", 1, HookOptions::default(), move |dispatch, event, _, _| {
        if !gate.enabled("enable") {
            return ParsedHookOutcome::Pass;
        }
        let mut reply = event.clone();
        reply.insert("unk".into(), FieldValue::Byte(1));
        let _ = dispatch.write_message(true, "C_END_MOVIE", Some(1), &reply);
        ParsedHookOutcome::Silenced
    })?;
    let switch = settings.clone();
    runtime.register_command(owner, &["skip"], move |_, dispatch, args| {
        if args.is_empty() {
            let on = switch.toggle("enable", true)?;
            chat.message(dispatch, Some(&prefix), if on { ": Enabled" } else { ": Disabled" })?;
        }
        Ok(Value::Null)
    })?;
    Ok(Port { settings: Some(settings), ..Port::new(owner) })
}
toolbox_plugin::export!("auto-cutscene", toolbox_plugin_auto_cutscene, install);
