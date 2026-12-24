//! Barsetrum: uses an item from the premium bar for Ninja and Berserker.
use anyhow::{Context, Result};
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    path::Path,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
};
use toolbox_plugin::{
    chat::Chat,
    ports::{Millis, Port, Services},
    runtime::{Owner, Runtime},
    Dispatch, FieldValue, HookOptions, ParsedHookOutcome,
};

const ID: &str = "barsetrum.js";

fn install(
    _root: &Path,
    runtime: &mut Runtime,
    owner: &Owner,
    dispatch: &mut Dispatch,
    chat: Arc<Chat>,
    _clock: Millis,
    services: &Services,
) -> Result<Port> {
    let prefix = services.label(ID, "barsetrum.js");
    let model = services
        .model
        .clone()
        .context("Barsetrum requires native game state")?;
    let settings = services.settings.get(ID)?;
    let enabled = Arc::new(AtomicBool::new(settings.enabled("enabled")));
    let gate = enabled.clone();
    runtime.register_command(owner, &["barsetrum"], move |_, dispatch, args| {
        if args.first().is_none_or(String::is_empty) {
            let old = !settings.toggle("enabled", true)?;
            enabled.store(!old, Ordering::Release);
            chat.message(
                dispatch,
                Some(&prefix),
                if old {
                    "barsetrum disabled."
                } else {
                    "barsetrum enabled."
                },
            )?;
        }
        Ok(Value::Null)
    })?;
    for name in ["C_USE_PREMIUM_SLOT", "S_ABNORMALITY_BEGIN"] {
        let version = dispatch.latest_version(name)?;
        let model = model.clone();
        let enabled = gate.clone();
        let scheduler = runtime.clone();
        let owned = owner.clone();
        runtime.hook_parsed(
            owner,
            dispatch,
            name,
            version,
            HookOptions::default(),
            move |_, event, _, _| {
                if !enabled.load(Ordering::Acquire) {
                    return ParsedHookOutcome::Pass;
                }
                let event = toolbox_plugin::game_model::packet(event);
                let me = model.me.snapshot();
                let trigger = if name == "C_USE_PREMIUM_SLOT" {
                    me["class"] == "assassin"
                        && event.get("set") == Some(&json!(533))
                        && event.get("slot") == Some(&json!(7))
                        && event.get("type") == Some(&json!(1))
                        && event.get("id") == Some(&json!(89067))
                } else {
                    me["class"] == "berserker"
                        && event.get("target") == Some(&me["gameId"])
                        && event.get("id") == Some(&json!(401713))
                };
                if trigger {
                    let _ = scheduler
                        .clone()
                        .timer(&owned, 350, None, |_, dispatch, _| {
                            dispatch.write_message(
                                true,
                                "C_USE_PREMIUM_SLOT",
                                Some(1),
                                &BTreeMap::from([
                                    ("set".into(), FieldValue::Int32(533)),
                                    ("slot".into(), FieldValue::Int32(9)),
                                    ("type".into(), FieldValue::Int32(1)),
                                    ("id".into(), FieldValue::Int32(150534)),
                                ]),
                            )?;
                            Ok(())
                        });
                }
                ParsedHookOutcome::Pass
            },
        )?;
    }
    Ok(Port::new(owner))
}
toolbox_plugin::export!("barsetrum.js", toolbox_plugin_barsetrum_js, install);
