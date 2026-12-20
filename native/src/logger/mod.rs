//! Native packet capture, settings and file workflows. The desktop renders
//! the inspector directly in GPUI; no HTTP/WS/React runtime is retained.
pub mod capture;
pub mod format;
pub mod hex;
pub mod registry;
pub fn local_time(timestamp: u64) -> String {
    i64::try_from(timestamp)
        .ok()
        .and_then(|seconds| chrono::DateTime::<chrono::Utc>::from_timestamp(seconds, 0))
        .map(|date| {
            date.with_timezone(&chrono::Local)
                .format("%H:%M:%S")
                .to_string()
        })
        .unwrap_or_else(|| timestamp.to_string())
}
use crate::{
    chat::Chat,
    ports::{Millis, Port, Services},
    runtime::{Owner, Runtime},
};
use anyhow::Result;
use std::{path::Path, sync::Arc};
use toolbox_core::{Dispatch, HookFilter, HookOptions, RawHookOutcome};
pub(crate) fn install(
    root: &Path,
    runtime: &mut Runtime,
    owner: &Owner,
    dispatch: &mut Dispatch,
    _chat: Arc<Chat>,
    clock: Millis,
    services: &Services,
) -> Result<Port> {
    let registry = services.logger.clone();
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
    let lease = registry.attach(
        &root.join("modules/packet-logger"),
        client,
        &label,
        clock,
        services.wake.clone(),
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
