//! No More Delayed Buffs: a buff that gets more stacks is shown right away.
use anyhow::{Context, Result};
use std::{collections::BTreeMap, path::Path, sync::Arc};
use toolbox_plugin::{
    chat::Chat,
    ports::{Millis, Port, Services},
    runtime::{Owner, Runtime},
    Dispatch, HookFilter, HookOptions,
};

fn install(
    _root: &Path,
    runtime: &mut Runtime,
    owner: &Owner,
    dispatch: &mut Dispatch,
    chat: Arc<Chat>,
    _clock: Millis,
    services: &Services,
) -> Result<Port> {
    if dispatch.major_patch_version() < 97 {
        chat.log("This mod fixes an x64 client issue and is unavailable on this patch.");
        return Ok(Port::new(owner));
    }
    let model = services
        .model
        .clone()
        .context("Delayed Buffs requires native game state")?;
    let begin = if dispatch.major_patch_version() <= 106 {
        4
    } else {
        5
    };
    let refresh_fields = dispatch
        .flat_layout("S_ABNORMALITY_REFRESH", Some(2))
        .ok()
        .flatten()
        .and_then(|layout| Some((layout.field("target")?, layout.field("stacks")?)));
    runtime.hook_lazy_readonly(
        owner,
        dispatch,
        "S_ABNORMALITY_REFRESH",
        2,
        HookOptions {
            order: 99999999.0,
            filter: HookFilter {
                fake: None,
                ..Default::default()
            },
            once: false,
        },
        move |dispatch, view, _, _| {
            if let (Some((f_target, f_stacks)), Some(reader)) =
                (refresh_fields, view.flat())
            {
                let stacks = reader
                    .read_i64(f_stacks)
                    .and_then(|v| u64::try_from(v).ok())
                    .unwrap_or(0);
                let target = reader.read_u64(f_target);
                if stacks < 2 || !target.is_some_and(|id| model.me.is(id)) {
                    return None;
                }
            }
            let Ok(event) = view.parsed(dispatch) else {
                return None;
            };
            let stacks = event
                .get("stacks")
                .map(toolbox_plugin::game_model::value)
                .and_then(|value| value.as_u64())
                .unwrap_or(0);
            let target = event
                .get("target")
                .map(toolbox_plugin::game_model::value)
                .and_then(|value| value.as_u64());
            if stacks < 2 || !target.is_some_and(|id| model.me.is(id)) {
                return None;
            }
            let target = event.get("target").unwrap().clone();
            let id = event.get("id").unwrap().clone();
            let duration = event.get("duration").unwrap().clone();
            let stacks_val = event.get("stacks").unwrap().clone();
            let _ = dispatch.write_message(
                false,
                "S_ABNORMALITY_END",
                Some(1),
                &BTreeMap::from([
                    ("target".into(), target.clone()),
                    ("id".into(), id.clone()),
                ]),
            );
            let _ = dispatch.write_message(
                false,
                "S_ABNORMALITY_BEGIN",
                Some(begin),
                &BTreeMap::from([
                    ("target".into(), target.clone()),
                    ("source".into(), target),
                    ("id".into(), id),
                    ("duration".into(), duration),
                    ("stacks".into(), stacks_val),
                ]),
            );
            Some(false)
        },
    )?;
    Ok(Port::new(owner))
}
toolbox_plugin::export!("no-more-delayed-buffs", toolbox_plugin_no_more_delayed_buffs, install);
