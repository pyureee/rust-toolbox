//! Just Spam F: one key gets you through NPC talks.
use anyhow::Result;
use serde_json::Value;
use std::{fs, path::Path, sync::Arc};
use toolbox_plugin::{
    chat::Chat,
    ports::{Millis, Port, Services},
    runtime::{Owner, Runtime},
    Dispatch, FieldValue, HookOptions, ParsedHookOutcome,
};

const ID: &str = "justspamf";

fn install(
    root: &Path,
    runtime: &mut Runtime,
    owner: &Owner,
    dispatch: &mut Dispatch,
    chat: Arc<Chat>,
    _clock: Millis,
    services: &Services,
) -> Result<Port> {
    let mut port = Port::new(owner);
    let prefix = services.label(ID, "JustSpamF");
    let settings = services.settings.get(ID)?;
    port.settings = Some(settings.clone());
    port.save = true;
    if dispatch.major_patch_version() == 92 {
        let definition = fs::read_to_string(root.join("modules/justspamf/S_DIALOG.def"))?;
        dispatch.add_definition("S_DIALOG", 99, &definition, true)?;
    }
    let version = dispatch.latest_version("S_DIALOG")?;
    let gate = settings.clone();
    runtime.hook_parsed(
        owner,
        dispatch,
        "S_DIALOG",
        version,
        HookOptions::default(),
        move |_, event, _, _| {
            if !gate.enabled("enabled") {
                return ParsedHookOutcome::Pass;
            }
            let Some(FieldValue::Array(buttons)) = event.get_mut("buttons") else {
                return ParsedHookOutcome::Pass;
            };
            if buttons.is_empty() {
                return ParsedHookOutcome::Pass;
            }
            for button in buttons {
                if let FieldValue::Object(button) = button {
                    let kind = button
                        .get("type")
                        .map(toolbox_plugin::game_model::value)
                        .and_then(|value| value.as_i64());
                    if kind.is_some_and(|kind| {
                        [1, 2, 3, 4, 5, 51, 53, 54, 55, 56, 63].contains(&kind)
                    }) {
                        let value = number_like(button.get("type"), 43);
                        button.insert("type".into(), value);
                    }
                }
            }
            let value = number_like(event.get("type"), 1);
            event.insert("type".into(), value);
            ParsedHookOutcome::Modified
        },
    )?;
    runtime.register_command(owner, &["jsf"], move |_, dispatch, args| {
        if args.first().is_none_or(String::is_empty) {
            let enabled = settings.toggle("enabled", true)?;
            chat.message(
                dispatch,
                Some(&prefix),
                if enabled { "enabled" } else { "disabled" },
            )?;
        }
        Ok(Value::Null)
    })?;
    Ok(port)
}

fn number_like(previous: Option<&FieldValue>, value: u32) -> FieldValue {
    match previous {
        Some(FieldValue::Int32(_)) => FieldValue::Int32(value as i32),
        Some(FieldValue::UInt16(_)) => FieldValue::UInt16(value as u16),
        Some(FieldValue::Int16(_)) => FieldValue::Int16(value as i16),
        Some(FieldValue::Byte(_)) => FieldValue::Byte(value as u8),
        _ => FieldValue::UInt32(value),
    }
}
toolbox_plugin::export!("justspamf", toolbox_plugin_justspamf, install);
