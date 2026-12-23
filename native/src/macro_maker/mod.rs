pub mod definition;
mod engine;
pub(crate) use engine::priest::is_replay as priest_replay;
pub(crate) mod skill_keys;
pub mod entry;
pub mod retired;
use crate::{
    chat::Chat,
    ports::{Millis, Port, Services},
    runtime::{Owner, Runtime},
};
use anyhow::{Context, Result};
use serde_json::Value;
use std::{path::Path, sync::Arc};
use toolbox_core::{Dispatch, HookFilter, HookOptions, RawHookOutcome};
pub(crate) fn install(
    root: &Path,
    runtime: &mut Runtime,
    owner: &Owner,
    dispatch: &mut Dispatch,
    chat: Arc<Chat>,
    clock: Millis,
    services: &Services,
) -> Result<Port> {
    let root = root.join("modules/macro-maker");
    let config: Value = serde_json::from_slice(&std::fs::read(root.join("config.json"))?)?;
    let model = services
        .model
        .clone()
        .context("Macro Maker requires native game state")?;
    model.initialize(dispatch, "me.abnormalities")?;
    let library = services
        .library
        .lock()
        .unwrap()
        .clone()
        .context("Macro Maker requires native Library")?;
    let combat = crate::settings::truthy(&config["repeaterOnlyInCombat"]);
    let engine = engine::Engine::new(
        &root,
        config,
        runtime.clone(),
        owner.clone(),
        clock,
        model,
        library,
        chat,
        services,
    );
    let state = engine.clone();
    runtime.on(owner, "game.enter_game", false, move |_, _, _| {
        state.load_if_enabled()
    })?;
    let state = engine.clone();
    runtime.on(owner, "game.leave_game", false, move |_, _, _| {
        state.stop(true);
        Ok(())
    })?;
    // Changing the character without the lobby is one login after another, which
    // GameState (-9999) doesn't report. The new class is known since -10000.
    let state = engine.clone();
    let game = services.game.clone();
    runtime.hook_event(
        owner,
        dispatch,
        "S_LOGIN",
        HookOptions {
            order: -9999.5,
            ..Default::default()
        },
        move |_, _| {
            if game.snapshot().state == crate::game::State::Ingame {
                state.stop(true);
                if let Err(error) = state.load(None) {
                    state.error(error);
                }
            }
            None
        },
    )?;
    if combat {
        for (name, enabled) in [
            ("game.me.enter_combat", true),
            ("game.me.leave_combat", false),
        ] {
            let state = engine.clone();
            runtime.on(owner, name, false, move |_, _, _| {
                state.combat(enabled)
            })?;
        }
        // What the game really sends tells when the chat box isn't open after all.
        for (name, cast) in [
            ("C_START_SKILL", true),
            ("C_START_TARGETED_SKILL", true),
            ("C_START_COMBO_INSTANT_SKILL", true),
            ("C_START_INSTANCE_SKILL", true),
            ("C_CHAT", false),
            ("C_WHISPER", false),
        ] {
            if dispatch.opcode_for_name(name).is_none() {
                continue;
            }
            let chat_box = engine.chat_box.clone();
            runtime.hook_raw(
                owner,
                dispatch,
                name,
                HookOptions {
                    order: f64::NEG_INFINITY,
                    ..Default::default()
                },
                move |_, _, _, _, _, _| {
                    if cast {
                        chat_box.cast();
                    } else {
                        chat_box.close();
                    }
                    RawHookOutcome::Pass
                },
            )?;
        }
    }
    let state = engine.clone();
    runtime.timer(owner, 1000, None, move |_, _, _| state.initial_load())?;
    let state = engine.clone();
    runtime.register_command(owner, &["macro"], move |_, dispatch, args| {
        state.command(dispatch, args)?;
        Ok(Value::Null)
    })?;
    engine.install_priest(runtime, dispatch)?;
    for (name, version) in [
        ("S_ACTION_STAGE", 9),
        ("S_START_COOLTIME_SKILL", 3),
        ("S_DECREASE_COOLTIME_SKILL", 3),
        ("S_ABNORMALITY_BEGIN", 4),
    ] {
        let state = engine.clone();
        let layout = dispatch.flat_layout(name, Some(version)).ok().flatten();
        let f_game_id = layout.as_ref().and_then(|l| l.field("gameId"));
        let f_skill = layout.as_ref().and_then(|l| l.field("skill"));
        let f_cooldown = layout.as_ref().and_then(|l| l.field("cooldown"));
        runtime.hook_lazy_readonly(
            owner,
            dispatch,
            name,
            version,
            HookOptions {
                order: if name == "S_ACTION_STAGE" {
                    f64::NEG_INFINITY
                } else {
                    f64::INFINITY
                },
                filter: HookFilter {
                    fake: if matches!(name, "S_ACTION_STAGE" | "S_ABNORMALITY_BEGIN") {
                        None
                    } else {
                        Some(false)
                    },
                    ..Default::default()
                },
                once: false,
            },
            move |dispatch, view, fake, _| {
                let result = match name {
                    "S_ABNORMALITY_BEGIN" => {
                        if !state
                            .abnormal_debug_flag
                            .load(std::sync::atomic::Ordering::Acquire)
                        {
                            return None;
                        }
                        view.parsed(dispatch).and_then(|event| {
                            let event = Value::Object(crate::game_model::packet(event));
                            state.abnormal(dispatch, &event)
                        })
                    }
                    "S_ACTION_STAGE" => {
                        if let (Some(f_gid), Some(reader)) = (f_game_id, view.flat()) {
                            if !state.is_me(reader.read_u64(f_gid).unwrap_or(0)) {
                                return None;
                            }
                        }
                        view.parsed(dispatch).and_then(|event| {
                            let event = Value::Object(crate::game_model::packet(event));
                            state.stage(dispatch, event, fake)
                        })
                    }
                    _ => {
                        if let (Some(f_skill), Some(f_cd), Some(reader)) =
                            (f_skill, f_cooldown, view.flat())
                        {
                            let skill_id = match reader.read_field(f_skill) {
                                Some(toolbox_core::FieldValue::SkillId(s))
                                | Some(toolbox_core::FieldValue::SkillId32(s)) => Some(s.id),
                                Some(v) => v.as_u64().map(|n| n as u32),
                                None => None,
                            };
                            if let (Some(skill), Some(cd)) = (skill_id, reader.read_f64(f_cd)) {
                                state.cooldown_values(skill, cd);
                                return None;
                            }
                        }
                        view.parsed(dispatch).map(|event| {
                            let event = Value::Object(crate::game_model::packet(event));
                            state.cooldown(&event);
                        })
                    }
                };
                if let Err(error) = result {
                    state.error(error);
                }
                None
            },
        )?;
    }
    let state = engine.clone();
    runtime.on(
        owner,
        "toolbox.before_reload.macro-maker",
        false,
        move |_, dispatch, _| state.before_reload(dispatch),
    )?;
    let state = engine.clone();
    runtime.on(
        owner,
        "toolbox.after_reload.macro-maker",
        false,
        move |_, dispatch, _| state.after_reload(dispatch),
    )?;
    let cleanup = engine.clone();
    let poll = engine.clone();
    let save = engine.clone();
    let restore = engine.clone();
    Ok(Port {
        owner: owner.clone(),
        settings: None,
        save: false,
        cleanup: Some(Arc::new(move || cleanup.stop(true))),
        poll: Some(Arc::new(move |dispatch| poll.poll(dispatch))),
        save_state: Some(Arc::new(move || save.save_state())),
        restore_state: Some(Arc::new(move |value| restore.restore_state(value))),
    })
}
