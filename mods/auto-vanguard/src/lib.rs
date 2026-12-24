//! Auto Vanguard: turns in Vanguard Requests as soon as they are done.
use anyhow::{Context, Result};
use serde_json::{json, Value};
use std::{
    path::Path,
    sync::{Arc, Mutex},
};
use toolbox_plugin::{
    chat::Chat,
    packet,
    ports::{Millis, Port, Services},
    runtime::{Owner, Runtime},
    Dispatch, HookOptions, ParsedHookOutcome,
};

const ID: &str = "auto-vanguard";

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
    let model = services
        .model
        .clone()
        .context("This mod requires native game state")?;
    let settings = services.settings.get(ID)?;
    let mut port = Port { settings: Some(settings.clone()), save: true, ..Port::new(owner) };
    let quests = Arc::new(Mutex::new(Vec::<Value>::new()));
    let complete: Arc<dyn Fn(&mut Runtime, &mut Dispatch) -> Result<()> + Send + Sync> =
        Arc::new({
            let quests = quests.clone();
            let owner = owner.clone();
            move |runtime, dispatch| {
                let pending: Vec<_> = quests.lock().unwrap().drain(..).rev().collect();
                for quest in pending {
                    packet::send(
                        dispatch,
                        "C_COMPLETE_DAILY_EVENT",
                        1,
                        json!({"id":quest}),
                    )?;
                }
                for kind in [0, 1] {
                    runtime.timer(&owner, 500, None, move |_, dispatch, _| {
                        packet::send(
                            dispatch,
                            "C_COMPLETE_EXTRA_EVENT",
                            1,
                            json!({"type":kind}),
                        )?;
                        Ok(())
                    })?;
                }
                Ok(())
            }
        });
    let quest = quests.clone();
    let flags = settings.clone();
    let state = model.clone();
    let messages = chat.clone();
    let label = prefix.clone();
    runtime.on(owner,"game.enter_game",false,move|_,dispatch,_|{quest.lock().unwrap().clear();let name=state.me.snapshot()["name"].as_str().unwrap_or("null").to_owned();if toolbox_plugin::settings::truthy(&flags.data()["exclude"][&name]){messages.message(dispatch,Some(&label),&format!(": Player &lt;{name}&gt; is currently excluded from auto-vanguard completion."))?;}Ok(())})?;
    let flags = settings.clone();
    let state = model.clone();
    let pending = quests.clone();
    let action = complete.clone();
    runtime.on(
        owner,
        "game.me.change_zone",
        false,
        move |runtime, dispatch, _| {
            if flags.enabled("enabled")
                && !state.me.in_battleground()
                && !pending.lock().unwrap().is_empty()
            {
                action(runtime, dispatch)?;
            }
            Ok(())
        },
    )?;
    let flags = settings.clone();
    let state = model.clone();
    let pending = quests.clone();
    let action = complete.clone();
    let scheduler = runtime.clone();
    runtime.hook_parsed(
        owner,
        dispatch,
        "S_COMPLETE_EVENT_MATCHING_QUEST",
        1,
        HookOptions::default(),
        move |dispatch, event, _, _| {
            if !flags.enabled("enabled") {
                return ParsedHookOutcome::Pass;
            }
            let name = state.me.snapshot()["name"]
                .as_str()
                .unwrap_or("null")
                .to_owned();
            if toolbox_plugin::settings::truthy(&flags.data()["exclude"][&name]) {
                return ParsedHookOutcome::Pass;
            }
            pending.lock().unwrap().push(
                event
                    .get("id")
                    .map(toolbox_plugin::game_model::value)
                    .unwrap_or(Value::Null),
            );
            if !state.me.in_battleground() {
                let _ = action(&mut scheduler.clone(), dispatch);
            }
            ParsedHookOutcome::Silenced
        },
    )?;
    let state = model.clone();
    runtime.register_command(owner,&["vg"],move|_,dispatch,args|{let name=state.me.snapshot()["name"].as_str().unwrap_or("null").to_owned();let response=match args.first().map(|value|value.to_lowercase()).as_deref(){
        None=>format!(": {}abled",if settings.toggle("enabled", true)?{"En"}else{"Dis"}),
        Some("add")=>{settings.mutate(false,|data|{data["exclude"][&name]=json!(true);Ok(())})?;format!(": Added player &lt;{name}&gt; to be excluded from auto-vanguard completion.")},
        Some("rm")=>{if !toolbox_plugin::settings::truthy(&settings.data()["exclude"][&name]){format!(": Player &lt;{name}&gt; has not been excluded from auto-vanguard completion yet.")}else{settings.mutate(false,|data|{data["exclude"].as_object_mut().context("Invalid exclusion map")?.remove(&name);Ok(())})?;format!(": Removed player &lt;{name}&gt; to be included in auto-vanguard completion.")}},_=>": Invalid argument. usage : vg [add|rm]".into()};chat.message(dispatch,Some(&prefix),&response)?;Ok(Value::Null)})?;
    let saved = quests.clone();
    port.save_state = Some(Arc::new(move || json!(*saved.lock().unwrap())));
    port.restore_state = Some(Arc::new(move |value| {
        *quests.lock().unwrap() = value.as_array().cloned().unwrap_or_default();
    }));
    Ok(port)
}
toolbox_plugin::export!("auto-vanguard", toolbox_plugin_auto_vanguard, install);
