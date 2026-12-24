//! Anywhere: opens banks, the wardrobe and the broker with a chat command.
use anyhow::Result;
use serde_json::Value;
use std::{collections::BTreeMap, path::Path, sync::Arc};
use toolbox_plugin::{
    chat::Chat,
    ports::{Millis, Port, Services},
    runtime::{Owner, Runtime},
    Dispatch, FieldValue, HookOptions, ParsedHookOutcome,
};

const ID: &str = "anywhere";

fn install(
    _root: &Path,
    runtime: &mut Runtime,
    owner: &Owner,
    _dispatch: &mut Dispatch,
    chat: Arc<Chat>,
    _clock: Millis,
    services: &Services,
) -> Result<Port> {
    let prefix = services.label(ID, "Anywhere");
    for (alias, slot) in [("bank", 1), ("gbank", 3), ("petbank", 9), ("wardrobe", 12)] {
        runtime.register_command(owner, &[alias], move |_, dispatch, _| {
            dispatch.write_message(
                true,
                "C_REQUEST_CONTRACT",
                Some(1),
                &BTreeMap::from([
                    ("type".into(), FieldValue::Int32(26)),
                    ("unk2".into(), FieldValue::Int32(0)),
                    ("unk3".into(), FieldValue::Int32(0)),
                    ("unk4".into(), FieldValue::Int32(slot)),
                    ("name".into(), FieldValue::String(String::new())),
                    ("data".into(), FieldValue::Bytes(vec![slot as u8, 0, 0, 0])),
                ]),
            )?;
            Ok(Value::Null)
        })?;
    }
    runtime.register_command(owner, &["broker"], |_, dispatch, _| {
        dispatch.write_message(
            false,
            "S_NPC_MENU_SELECT",
            Some(1),
            &BTreeMap::from([("type".into(), FieldValue::UInt32(28))]),
        )?;
        Ok(Value::Null)
    })?;
    let owned = owner.clone();
    runtime.register_command(owner, &["contact"], move |runtime, dispatch, args| {
        if let Some(id) = args
            .first()
            .and_then(|arg| toolbox_plugin::js_number::bigint(arg).ok())
            .filter(|id| id.nonzero)
        {
            chat.message(
                dispatch,
                Some(&prefix),
                &format!("Trying to contact NPC with ID: {}", id.decimal),
            )?;
            dispatch.write_message(
                true,
                "C_NPC_CONTACT",
                Some(2),
                &BTreeMap::from([("gameId".into(), FieldValue::UInt64(id.low))]),
            )?;
        } else {
            let chat = chat.clone();
            let prefix = prefix.clone();
            runtime.hook_parsed(
                &owned,
                dispatch,
                "C_NPC_CONTACT",
                2,
                HookOptions {
                    once: true,
                    ..Default::default()
                },
                move |dispatch, event, _, _| {
                    let id = event
                        .get("gameId")
                        .map(toolbox_plugin::game_model::value)
                        .unwrap_or(Value::Null);
                    chat.log(&format!("NPC contact: {event:?}"));
                    let _ = chat.message(
                        dispatch,
                        Some(&prefix),
                        &format!("Contacted NPC with ID: {id}"),
                    );
                    ParsedHookOutcome::Pass
                },
            )?;
        }
        Ok(Value::Null)
    })?;
    Ok(Port::new(owner))
}
toolbox_plugin::export!("anywhere", toolbox_plugin_anywhere, install);
