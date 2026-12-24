//! Friendlist Fix: fixes the crash and freeze of the friend list.
use anyhow::Result;
use serde_json::{json, Value};
use std::{
    fs,
    path::Path,
    sync::{Arc, Mutex},
};
use toolbox_plugin::{
    chat::Chat,
    packet,
    ports::{Millis, Port, Services},
    runtime::{Owner, Runtime},
    Dispatch, HookFilter, HookOptions, ParsedHookOutcome,
};

struct State {
    refresh: bool,
    friends: Option<Value>,
    incoming: bool,
    updating: bool,
}
fn empty(dispatch: &mut Dispatch) -> Result<()> {
    packet::send(
        dispatch,
        "S_FRIEND_LIST",
        99,
        json!({"personalNote":"","friends":[]}),
    )?;
    Ok(())
}
fn install(
    root: &Path,
    runtime: &mut Runtime,
    owner: &Owner,
    dispatch: &mut Dispatch,
    _chat: Arc<Chat>,
    _clock: Millis,
    _services: &Services,
) -> Result<Port> {
    for name in ["S_FRIEND_LIST", "S_UPDATE_FRIEND_INFO"] {
        let definition = fs::read_to_string(
            root.join("modules/friendlist-fix")
                .join(format!("{name}.99.def")),
        )?;
        dispatch.add_definition(name, 99, &definition, true)?;
    }
    let state = Arc::new(Mutex::new(State {
        refresh: false,
        friends: None,
        incoming: false,
        updating: false,
    }));
    let cache = state.clone();
    let version = dispatch.latest_version("S_SELECT_USER")?;
    runtime.hook_parsed(
        owner,
        dispatch,
        "S_SELECT_USER",
        version,
        HookOptions::default(),
        move |_, _, _, _| {
            cache.lock().unwrap().incoming = false;
            ParsedHookOutcome::Pass
        },
    )?;
    let version = dispatch.latest_version("S_LOAD_TOPO")?;
    runtime.hook_parsed(
        owner,
        dispatch,
        "S_LOAD_TOPO",
        version,
        HookOptions::default(),
        |dispatch, _, _, _| {
            let _ = empty(dispatch);
            ParsedHookOutcome::Pass
        },
    )?;
    let cache = state.clone();
    runtime.hook_parsed(
        owner,
        dispatch,
        "S_FRIEND_LIST",
        99,
        HookOptions::default(),
        move |dispatch, event, _, _| {
            let value = Value::Object(toolbox_plugin::game_model::packet(event));
            let incoming = value["friends"]
                .as_array()
                .is_some_and(|friends| friends.iter().any(|friend| friend["type"] == 2));
            {
                let mut cache = cache.lock().unwrap();
                cache.friends = Some(value);
                cache.incoming = incoming;
            }
            let _ = empty(dispatch);
            ParsedHookOutcome::Pass
        },
    )?;
    let cache = state.clone();
    runtime.hook_parsed(
        owner,
        dispatch,
        "S_FRIEND_LIST",
        99,
        HookOptions {
            filter: HookFilter {
                fake: Some(true),
                ..Default::default()
            },
            ..Default::default()
        },
        move |_, _, _, _| {
            let cache = cache.lock().unwrap();
            if cache.incoming && !cache.refresh {
                ParsedHookOutcome::Silenced
            } else {
                ParsedHookOutcome::Pass
            }
        },
    )?;
    let cache = state.clone();
    let version = dispatch.latest_version("C_UPDATE_FRIEND_INFO")?;
    runtime.hook_parsed(
        owner,
        dispatch,
        "C_UPDATE_FRIEND_INFO",
        version,
        HookOptions::default(),
        move |dispatch, _, _, _| {
            cache.lock().unwrap().updating = true;
            let _ = empty(dispatch);
            ParsedHookOutcome::Pass
        },
    )?;
    let cache = state.clone();
    runtime.hook_parsed(owner,dispatch,"S_UPDATE_FRIEND_INFO",99,HookOptions::default(),move|dispatch,event,_,_|{let value=Value::Object(toolbox_plugin::game_model::packet(event));let(updating,friends)={let cache=cache.lock().unwrap();(cache.updating,cache.friends.clone())};
        if !updating{if let Some(first)=value["friends"].as_array().and_then(|friends|friends.first()).filter(|first|first["status"]==0){if let Ok(version)=dispatch.latest_version("S_DUNGEON_EVENT_MESSAGE"){let _=packet::send(dispatch,"S_DUNGEON_EVENT_MESSAGE",version,json!({"type":1,"chat":0,"channel":27,"message":format!("{} has come online.",first["name"].as_str().unwrap_or("undefined"))}));}}return ParsedHookOutcome::Silenced;}
        if let Some(friends)=friends{{let mut cache=cache.lock().unwrap();if cache.incoming{cache.refresh=true;}}let _=packet::send(dispatch,"S_FRIEND_LIST",99,json!({"personalNote":friends["personalNote"],"friends":friends["friends"]}));let mut cache=cache.lock().unwrap();cache.updating=false;cache.refresh=false;}ParsedHookOutcome::Pass
    })?;
    for name in [
        "S_RESULT_CHANGE_MY_PROFILE",
        "S_DELETE_FRIEND",
        "C_EDIT_FRIEND_GROUP",
        "C_ADD_FRIEND_GROUP",
    ] {
        let version = dispatch.latest_version(name)?;
        let cache = state.clone();
        runtime.hook_parsed(
            owner,
            dispatch,
            name,
            version,
            HookOptions::default(),
            move |_, event, _, _| {
                let value = toolbox_plugin::game_model::packet(event);
                let mut cache = cache.lock().unwrap();
                if let Some(friends) = cache.friends.as_mut() {
                    match name {
                        "S_RESULT_CHANGE_MY_PROFILE" => {
                            friends["personalNote"] =
                                value.get("text").cloned().unwrap_or(Value::Null)
                        }
                        "S_DELETE_FRIEND" => {
                            if let Some(friends) = friends["friends"].as_array_mut() {
                                let mut index = 0;
                                while index < friends.len() {
                                    if friends[index]["playerId"]
                                        == value.get("id").cloned().unwrap_or(Value::Null)
                                    {
                                        friends.remove(index);
                                    }
                                    index += 1;
                                }
                            }
                        }
                        "C_EDIT_FRIEND_GROUP" => {
                            let target = value
                                .get("friends")
                                .and_then(Value::as_array)
                                .and_then(|friends| friends.first())
                                .map(|friend| friend["playerId"].clone());
                            if let Some(target) = target {
                                if let Some(friends) = friends["friends"].as_array_mut() {
                                    for friend in friends {
                                        if friend["playerId"] == target {
                                            friend["group"] =
                                                value.get("id").cloned().unwrap_or(Value::Null);
                                        }
                                    }
                                }
                            }
                        }
                        "C_ADD_FRIEND_GROUP" => {
                            if let (Some(targets), Some(friends)) = (
                                value.get("friends").and_then(Value::as_array),
                                friends["friends"].as_array_mut(),
                            ) {
                                let mut index = 0;
                                for friend in friends {
                                    if targets.get(index) == Some(&friend["playerId"]) {
                                        friend["group"] =
                                            value.get("id").cloned().unwrap_or(Value::Null);
                                        index += 1;
                                    }
                                }
                            }
                        }
                        _ => {}
                    }
                }
                ParsedHookOutcome::Pass
            },
        )?;
    }
    let saved = state.clone();
    let restored = state;
    Ok(Port {
        save_state: Some(Arc::new(move || {
            let cache = saved.lock().unwrap();
            json!({
                "friends": cache.friends,
                "incoming": cache.incoming,
                "updating": cache.updating,
                "refresh": cache.refresh,
            })
        })),
        restore_state: Some(Arc::new(move |value| {
            let mut cache = restored.lock().unwrap();
            cache.friends = (!value["friends"].is_null()).then(|| value["friends"].clone());
            cache.incoming = value["incoming"].as_bool().unwrap_or(false);
            cache.updating = value["updating"].as_bool().unwrap_or(false);
            cache.refresh = value["refresh"].as_bool().unwrap_or(false);
        })),
        ..Port::new(owner)
    })
}
toolbox_plugin::export!("friendlist-fix", toolbox_plugin_friendlist_fix, install);
