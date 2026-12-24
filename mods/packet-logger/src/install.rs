use crate::registry::Registry;
use anyhow::{Context, Result};
use std::{
    path::Path,
    sync::{Arc, LazyLock, OnceLock},
};
use toolbox_plugin::{
    chat::Chat,
    inspector::{Newest, Sessions},
    ports::{Millis, Port, Services},
    runtime::{Owner, Runtime},
    Dispatch, HookFilter, HookOptions, RawHookOutcome,
};

/// One for all connections: the window in the app shows them together.
static REGISTRY: LazyLock<Arc<Registry>> = LazyLock::new(Default::default);
static NEWEST: OnceLock<Newest> = OnceLock::new();

pub(crate) fn open(newest: Newest) -> Arc<dyn Sessions> {
    let _ = NEWEST.set(newest);
    REGISTRY.clone()
}
pub(crate) fn install(
    root: &Path,
    runtime: &mut Runtime,
    owner: &Owner,
    dispatch: &mut Dispatch,
    _chat: Arc<Chat>,
    clock: Millis,
    services: &Services,
) -> Result<Port> {
    let newest = *NEWEST.get().context("The app has not opened it")?;
    let client = services
        .client
        .as_ref()
        .map(|client| client.client_id)
        .unwrap_or(0);
    let label = services
        .client
        .as_ref()
        .map(|client| client.server_name.clone())
        .unwrap_or_default();
    let lease = REGISTRY.attach(
        &root.join("modules/packet-logger"),
        client,
        &label,
        clock,
        services.wake.clone(),
        newest,
    )?;
    let capture = lease.capture();
    let state = capture.clone();
    runtime.hook_raw(
        owner,
        dispatch,
        "*",
        HookOptions {
            order: f64::NEG_INFINITY,
            ..Default::default()
        },
        move |_, code, bytes, incoming, _, _| {
            state.original_for(code, bytes, incoming);
            RawHookOutcome::Pass
        },
    )?;
    let state = capture.clone();
    runtime.hook_raw(
        owner,
        dispatch,
        "*",
        HookOptions {
            order: f64::INFINITY,
            filter: HookFilter {
                fake: None,
                silenced: None,
                ..Default::default()
            },
            once: false,
        },
        move |dispatch, code, bytes, _, _, meta| {
            state.final_packet(dispatch, code, bytes, meta);
            RawHookOutcome::Pass
        },
    )?;
    let state = capture.clone();
    runtime.timer(owner, 100, Some(100), move |_, _, _| state.flush())?;
    let state = capture.clone();
    runtime.register_command(owner, &["logger"], move |_, _, _| {
        state.open_requested();
        Ok(serde_json::Value::Null)
    })?;
    let poll = lease.clone();
    let cleanup = lease.clone();
    Ok(Port {
        owner: owner.clone(),
        settings: None,
        save: false,
        cleanup: Some(Arc::new(move || cleanup.close())),
        poll: Some(Arc::new(move |dispatch| {
            poll.poll(dispatch);
            Ok(())
        })),
        save_state: None,
        restore_state: None,
    })
}
