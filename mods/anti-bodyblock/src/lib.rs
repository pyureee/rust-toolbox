//! Anti Bodyblock: party members can't block your way.
use anyhow::Result;
use indexmap::IndexSet;
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    path::Path,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
};
use toolbox_plugin::{
    chat::Chat,
    ports::{Millis, Port, Services},
    runtime::{Owner, Runtime},
    Dispatch, FieldValue, HookOptions, Name, ParsedHookOutcome,
};

const ID: &str = "anti-bodyblock";

fn install(
    _root: &Path,
    runtime: &mut Runtime,
    owner: &Owner,
    dispatch: &mut Dispatch,
    chat: Arc<Chat>,
    _clock: Millis,
    services: &Services,
) -> Result<Port> {
    let mut port = Port::new(owner);
    let prefix = services.label(ID, "Anti Bodyblock");
    let members = Arc::new(Mutex::new(IndexSet::<u64>::new()));
    let cache = Arc::new(Mutex::new(BTreeMap::<Name, FieldValue>::new()));
    let settings = services.settings.get(ID)?;
    let enabled = Arc::new(AtomicBool::new(settings.enabled("enabled")));
    let interval = Arc::new(Mutex::new(None::<u64>));
    let saved_members = members.clone();
    let saved_enabled = enabled.clone();
    let restored_members = members.clone();
    let restored_enabled = enabled.clone();
    port.save_state = Some(Arc::new(move || {
        json!({
            "members": saved_members.lock().unwrap().iter().copied().collect::<Vec<_>>(),
            "enabled": saved_enabled.load(Ordering::Acquire),
        })
    }));
    port.restore_state = Some(Arc::new(move |value| {
        if let Some(arr) = value["members"].as_array() {
            *restored_members.lock().unwrap() =
                arr.iter().filter_map(Value::as_u64).collect();
        }
        if let Some(en) = value["enabled"].as_bool() {
            restored_enabled.store(en, Ordering::Release);
        }
    }));
    let send: Arc<dyn Fn(&mut Dispatch) -> Result<()> + Send + Sync> = Arc::new({
        let members = members.clone();
        let cache = cache.clone();
        move |dispatch| {
            let ids: Vec<_> = members.lock().unwrap().iter().copied().collect();
            let cache = cache.lock().unwrap().clone();
            for id in ids {
                let mut packet = BTreeMap::from([
                    ("leader".into(), FieldValue::UInt64(id)),
                    ("unk4".into(), FieldValue::Byte(1)),
                ]);
                for key in ["unk1", "unk2", "unk3"] {
                    if let Some(value) = cache.get(key) {
                        packet.insert(key.into(), value.clone());
                    }
                }
                dispatch.write_message(false, "S_PARTY_INFO", Some(1), &packet)?;
            }
            Ok(())
        }
    });
    let gate = enabled.clone();
    let timer = interval.clone();
    let action = send.clone();
    let owned = owner.clone();
    runtime.on(owner, "game.enter_game", false, move |runtime, _, _| {
        if gate.load(Ordering::Acquire) {
            let action = action.clone();
            *timer.lock().unwrap() = Some(runtime.timer(
                &owned,
                5000,
                Some(5000),
                move |_, dispatch, _| action(dispatch),
            )?);
        }
        Ok(())
    })?;
    let owned = owner.clone();
    runtime.register_command(owner, &["bb"], move |runtime, dispatch, _| {
        let old = !settings.toggle("enabled", true)?;
        enabled.store(!old, Ordering::Release);
        if !old {
            let action = send.clone();
            *interval.lock().unwrap() = Some(runtime.timer(
                &owned,
                5000,
                Some(5000),
                move |_, dispatch, _| action(dispatch),
            )?);
        } else if let Some(id) = *interval.lock().unwrap() {
            runtime.cancel_timer(id);
        }
        chat.message(
            dispatch,
            Some(&prefix),
            &format!("Anti-bodyblock enabled: {}", !old),
        )?;
        Ok(Value::Null)
    })?;
    runtime.hook_parsed(
        owner,
        dispatch,
        "S_PARTY_INFO",
        1,
        HookOptions::default(),
        move |_, event, _, _| {
            *cache.lock().unwrap() = event.clone();
            ParsedHookOutcome::Pass
        },
    )?;
    runtime.hook_parsed(
        owner,
        dispatch,
        "S_PARTY_MEMBER_LIST",
        7,
        HookOptions::default(),
        move |_, event, _, _| {
            let mut ids = members.lock().unwrap();
            ids.clear();
            if let Some(FieldValue::Array(members)) = event.get("members") {
                for member in members {
                    if let FieldValue::Object(member) = member {
                        if member.get("online") == Some(&FieldValue::Bool(true)) {
                            if let Some(FieldValue::UInt64(id)) = member.get("gameId") {
                                ids.insert(*id);
                            }
                        }
                    }
                }
            }
            ParsedHookOutcome::Pass
        },
    )?;
    Ok(port)
}
toolbox_plugin::export!("anti-bodyblock", toolbox_plugin_anti_bodyblock, install);
