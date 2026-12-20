use crate::{
    chat::Chat,
    packet,
    ports::{Port, Services},
    runtime::{Owner, Runtime},
};
use anyhow::{Context, Result};
use indexmap::IndexMap;
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use toolbox_core::{Dispatch, FieldValue, HookOptions, ParsedHookOutcome};
pub(crate) fn install(
    id: &str,
    runtime: &mut Runtime,
    owner: &Owner,
    dispatch: &mut Dispatch,
    chat: Arc<Chat>,
    services: &Services,
) -> Result<Port> {
    let prefix = services
        .labels
        .get(id)
        .cloned()
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| {
            crate::ports::revisions_shared()[id]["label"]
                .as_str()
                .unwrap_or(id)
                .into()
        });
    let model = services
        .model
        .clone()
        .context("This mod requires native game state")?;
    let settings = services.settings.get(id)?;
    let mut port = Port {
        owner: owner.clone(),
        settings: Some(settings.clone()),
        save: id != "auto-loot",
        cleanup: None,
        poll: None,
        save_state: None,
        restore_state: None,
    };
    match id {
        "auto-vanguard" => {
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
            runtime.on(owner,"game.enter_game",false,move|_,dispatch,_|{quest.lock().unwrap().clear();let name=state.me.snapshot()["name"].as_str().unwrap_or("null").to_owned();if crate::settings::truthy(&flags.data()["exclude"][&name]){messages.message(dispatch,Some(&label),&format!(": Player &lt;{name}&gt; is currently excluded from auto-vanguard completion."))?;}Ok(())})?;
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
                    if crate::settings::truthy(&flags.data()["exclude"][&name]) {
                        return ParsedHookOutcome::Pass;
                    }
                    pending.lock().unwrap().push(
                        event
                            .get("id")
                            .map(crate::game_model::value)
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
                None=>format!(": {}abled",if settings.toggle("enabled",false)?{"En"}else{"Dis"}),
                Some("add")=>{settings.mutate(false,|data|{data["exclude"][&name]=json!(true);Ok(())})?;format!(": Added player &lt;{name}&gt; to be excluded from auto-vanguard completion.")},
                Some("rm")=>{if !crate::settings::truthy(&settings.data()["exclude"][&name]){format!(": Player &lt;{name}&gt; has not been excluded from auto-vanguard completion yet.")}else{settings.mutate(false,|data|{data["exclude"].as_object_mut().context("Invalid exclusion map")?.remove(&name);Ok(())})?;format!(": Removed player &lt;{name}&gt; to be included in auto-vanguard completion.")}},_=>": Invalid argument. usage : vg [add|rm]".into()};chat.message(dispatch,Some(&prefix),&response)?;Ok(Value::Null)})?;
            let saved = quests.clone();
            port.save_state = Some(Arc::new(move || json!(*saved.lock().unwrap())));
            port.restore_state = Some(Arc::new(move |value| {
                *quests.lock().unwrap() = value.as_array().cloned().unwrap_or_default();
            }));
        }
        "auto-loot" => {
            let engine = Arc::new(Looter {
                runtime: runtime.clone(),
                owner: owner.clone(),
                model: model.clone(),
                settings: settings.clone(),
                state: Mutex::new(LootState {
                    location: None,
                    items: IndexMap::new(),
                    timeout: None,
                }),
            });
            let weak = Arc::downgrade(&engine);
            runtime.on(owner, "game.me.change_zone", false, move |_, _, _| {
                if let Some(engine) = weak.upgrade() {
                    engine.state.lock().unwrap().items.clear();
                }
                Ok(())
            })?;
            let engine_ref = engine.clone();
            runtime.hook_parsed(
                owner,
                dispatch,
                "S_RETURN_TO_LOBBY",
                1,
                HookOptions::default(),
                move |_, _, _, _| {
                    engine_ref.state.lock().unwrap().items.clear();
                    ParsedHookOutcome::Pass
                },
            )?;
            for (name, version) in [("S_SPAWN_ME", 3), ("C_PLAYER_LOCATION", 5)] {
                let engine_ref = engine.clone();
                runtime.hook_parsed(
                    owner,
                    dispatch,
                    name,
                    version,
                    HookOptions::default(),
                    move |_, event, _, _| {
                        if let Some(FieldValue::Vec3(location)) = event.get("loc") {
                            engine_ref.state.lock().unwrap().location = Some((*location).into());
                        }
                        ParsedHookOutcome::Pass
                    },
                )?;
            }
            runtime.hook_parsed(
                owner,
                dispatch,
                "S_SYSTEM_MESSAGE",
                1,
                HookOptions::default(),
                |_, event, _, _| {
                    if event.get("message") == Some(&FieldValue::String("@41".into())) {
                        ParsedHookOutcome::Silenced
                    } else {
                        ParsedHookOutcome::Pass
                    }
                },
            )?;
            let engine_ref = engine.clone();
            runtime.hook_parsed(
                owner,
                dispatch,
                "C_TRY_LOOT_DROPITEM",
                4,
                HookOptions::default(),
                move |_, _, _, _| {
                    if engine_ref.settings.enabled("enable")
                        && engine_ref.state.lock().unwrap().timeout.is_none()
                    {
                        let delay = engine_ref.number("interval");
                        let _ = engine_ref.schedule(delay, true);
                    }
                    ParsedHookOutcome::Pass
                },
            )?;
            let engine_ref = engine.clone();
            runtime.hook_parsed(
                owner,
                dispatch,
                "S_DESPAWN_DROPITEM",
                4,
                HookOptions::default(),
                move |_, event, _, _| {
                    if let Some(FieldValue::UInt64(id)) = event.get("gameId") {
                        engine_ref.state.lock().unwrap().items.shift_remove(id);
                    }
                    ParsedHookOutcome::Pass
                },
            )?;
            let engine_ref = engine.clone();
            runtime.hook_parsed(
                owner,
                dispatch,
                "S_SPAWN_DROPITEM",
                8,
                HookOptions::default(),
                move |dispatch, event, _, _| {
                    let event = crate::game_model::packet(event);
                    let id = event.get("item").and_then(Value::as_i64).unwrap_or(0);
                    let player = engine_ref.model.me.snapshot()["playerId"].clone();
                    let cfg = engine_ref.settings.data_shared();
                    let blacklisted = cfg["blacklist"]
                        .as_array()
                        .is_some_and(|values| values.contains(&json!(id)));
                    let owner = event
                        .get("owners")
                        .and_then(Value::as_array)
                        .is_some_and(|owners| owners.contains(&player));
                    if !blacklisted && !(8000..=8024).contains(&id) && owner {
                        if let (Some(id), Some(location)) = (
                            event.get("gameId").and_then(Value::as_u64),
                            event.get("loc"),
                        ) {
                            if let (Some(x), Some(y), Some(z)) = (
                                location["x"].as_f64(),
                                location["y"].as_f64(),
                                location["z"].as_f64(),
                            ) {
                                engine_ref.state.lock().unwrap().items.insert(
                                    id,
                                    Drop {
                                        location: crate::library::Position { x, y, z },
                                        priority: 0,
                                    },
                                );
                            }
                        }
                        if engine_ref.settings.enabled("enableAuto")
                            && engine_ref.state.lock().unwrap().timeout.is_none()
                        {
                            if let Err(error) = engine_ref.try_loot(dispatch) {
                                engine_ref
                                    .runtime
                                    .record_error(format!("Auto Loot: {error:#}"));
                            }
                        }
                    }
                    ParsedHookOutcome::Pass
                },
            )?;
            let engine_ref = engine.clone();
            runtime.register_command(owner, &["loot"], move |_, dispatch, args| {
                let automatic = args
                    .first()
                    .is_some_and(|arg| arg.eq_ignore_ascii_case("auto"));
                let enabled = engine_ref
                    .settings
                    .toggle(if automatic { "enableAuto" } else { "enable" }, false)?;
                chat.message(
                    dispatch,
                    Some(&prefix),
                    &format!(
                        "{}{}abled",
                        if automatic { "auto-loot " } else { "" },
                        if enabled { "en" } else { "dis" }
                    ),
                )?;
                Ok(Value::Null)
            })?;
            let saved = engine.clone();
            port.save_state = Some(Arc::new(move || {
                let state = saved.state.lock().unwrap();
                let loc = state.location.map(|p| json!({"x": p.x, "y": p.y, "z": p.z}));
                let items: Vec<Value> = state
                    .items
                    .iter()
                    .map(|(id, drop)| {
                        json!({
                            "id": id,
                            "x": drop.location.x,
                            "y": drop.location.y,
                            "z": drop.location.z,
                            "priority": drop.priority,
                        })
                    })
                    .collect();
                json!({"location": loc, "items": items})
            }));
            let restored = engine.clone();
            port.restore_state = Some(Arc::new(move |value| {
                let mut state = restored.state.lock().unwrap();
                if let (Some(x), Some(y), Some(z)) = (
                    value["location"]["x"].as_f64(),
                    value["location"]["y"].as_f64(),
                    value["location"]["z"].as_f64(),
                ) {
                    state.location = Some(crate::library::Position { x, y, z });
                }
                if let Some(items) = value["items"].as_array() {
                    for item in items {
                        if let (Some(id), Some(x), Some(y), Some(z)) = (
                            item["id"].as_u64(),
                            item["x"].as_f64(),
                            item["y"].as_f64(),
                            item["z"].as_f64(),
                        ) {
                            state.items.insert(
                                id,
                                Drop {
                                    location: crate::library::Position { x, y, z },
                                    priority: item["priority"].as_u64().unwrap_or(0),
                                },
                            );
                        }
                    }
                }
            }));
            port.cleanup = Some(Arc::new(move || {
                let _ = &engine;
            }));
        }
        _ => anyhow::bail!("No inventory port for {id}"),
    }
    Ok(port)
}
struct Drop {
    location: crate::library::Position,
    priority: u64,
}
struct LootState {
    location: Option<crate::library::Position>,
    items: IndexMap<u64, Drop>,
    timeout: Option<u64>,
}
struct Looter {
    runtime: Runtime,
    owner: Owner,
    model: Arc<crate::game_model::Model>,
    settings: Arc<crate::settings::Settings>,
    state: Mutex<LootState>,
}
impl Looter {
    fn number(&self, key: &str) -> f64 {
        let cfg = self.settings.data_shared();
        cfg.get(key)
            .map(crate::js_number::number)
            .unwrap_or(f64::NAN)
    }
    fn schedule(self: &Arc<Self>, delay: f64, tracked: bool) -> Result<()> {
        let weak = Arc::downgrade(self);
        let id = self.runtime.clone().timer(
            &self.owner,
            crate::js_number::timeout(delay),
            None,
            move |_, dispatch, _| {
                if let Some(engine) = weak.upgrade() {
                    engine.try_loot(dispatch)?;
                }
                Ok(())
            },
        )?;
        if tracked {
            self.state.lock().unwrap().timeout = Some(id);
        }
        Ok(())
    }
    fn try_loot(self: &Arc<Self>, dispatch: &mut Dispatch) -> Result<()> {
        let old = self.state.lock().unwrap().timeout.take();
        if let Some(id) = old {
            self.runtime.clone().cancel_timer(id);
        }
        if self.state.lock().unwrap().items.is_empty()
            || self.model.me.mounted()
            || (!self.settings.enabled("enable") && !self.settings.enabled("enableAuto"))
        {
            return Ok(());
        }
        let selected = {
            let mut state = self.state.lock().unwrap();
            let location = state.location.context("Player location is unavailable")?;
            let mut items: Vec<_> = state
                .items
                .iter()
                .map(|(id, item)| (*id, item.priority, item.location))
                .collect();
            items.sort_by_key(|(_, priority, _)| *priority);
            let selected = items.into_iter().find(|(_, _, target)| {
                crate::library::dist_3d(location, *target) <= self.number("radius")
            });
            if let Some((id, _, _)) = selected {
                let item = state.items.get_mut(&id).unwrap();
                item.priority = item.priority.saturating_add(1);
                Some((id, item.priority))
            } else {
                None
            }
        };
        if let Some((id, priority)) = selected {
            packet::send(dispatch, "C_TRY_LOOT_DROPITEM", 4, json!({"gameId":id}))?;
            let delay = (self.number("interval") * priority as f64).min(self.number("throttleMax"));
            self.schedule(delay, true)?;
        } else if self.settings.enabled("enableAuto") {
            self.schedule(self.number("scanInterval"), false)?;
        }
        Ok(())
    }
}
