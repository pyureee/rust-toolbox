//! AFKer: the game sends you back to character select after an hour without moving.
//! This stops that message.
use anyhow::Result;
use serde_json::Value;
use std::{
    path::Path,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    },
};
use toolbox_plugin::{
    chat::Chat,
    ports::{Millis, Port, Services},
    runtime::{Owner, Runtime},
    Dispatch, FieldValue, HookOptions, RawHookOutcome,
};

const ID: &str = "afker";
const HOUR: u64 = 3_600_000;

fn install(
    _root: &Path,
    runtime: &mut Runtime,
    owner: &Owner,
    dispatch: &mut Dispatch,
    chat: Arc<Chat>,
    clock: Millis,
    services: &Services,
) -> Result<Port> {
    let prefix = services.label(ID, "AFKer");
    let settings = services.settings.get(ID)?;
    let moved = Arc::new(AtomicU64::new(clock()));

    let (last, now) = (moved.clone(), clock.clone());
    let kind = dispatch.flat_layout("C_PLAYER_LOCATION", Some(5)).ok().flatten().and_then(|layout| layout.field("type"));
    runtime.hook_lazy_readonly(owner, dispatch, "C_PLAYER_LOCATION", 5, HookOptions::default(), move |dispatch, view, _, _| {
        let kind = match (kind, view.flat()) {
            (Some(field), Some(reader)) => reader.read_u32(field).map(u64::from),
            _ => view.parsed(dispatch).ok().and_then(|event| event.get("type")).and_then(FieldValue::as_u64),
        };
        if matches!(kind, Some(0 | 1 | 5 | 6)) {
            last.store(now(), Ordering::Relaxed);
        }
        None
    })?;
    let gate = settings.clone();
    runtime.hook_raw(owner, dispatch, "C_RETURN_TO_LOBBY", HookOptions::default(), move |_, _, _, _, _, _| {
        let still = clock().saturating_sub(moved.load(Ordering::Relaxed));
        if still >= HOUR && gate.enabled("enabled") { RawHookOutcome::Silenced } else { RawHookOutcome::Pass }
    })?;
    let switch = settings.clone();
    runtime.register_command(owner, &["afker"], move |_, dispatch, _| {
        let on = switch.toggle("enabled", true)?;
        chat.message(dispatch, Some(&prefix), if on { "Enabled" } else { "Disabled" })?;
        Ok(Value::Null)
    })?;
    Ok(Port { settings: Some(settings), save: true, ..Port::new(owner) })
}
toolbox_plugin::export!("afker", toolbox_plugin_afker, install);
