//! Auto Loot: picks up items on the ground for you.
use anyhow::{Context, Result};
use indexmap::IndexMap;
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
    Dispatch, FieldValue, HookOptions, ParsedHookOutcome,
};

const ID: &str = "auto-loot";

fn install(
    _root: &Path,
    runtime: &mut Runtime,
    owner: &Owner,
    dispatch: &mut Dispatch,
    chat: Arc<Chat>,
    _clock: Millis,
    services: &Services,
) -> Result<Port> {
    let prefix = services.label(ID, "Auto Loot");
    let model = services
        .model
        .clone()
        .context("This mod requires native game state")?;
    let settings = services.settings.get(ID)?;
    let mut port = Port { settings: Some(settings.clone()), save: false, ..Port::new(owner) };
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
            let event = toolbox_plugin::game_model::packet(event);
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
                                location: toolbox_plugin::library::Position { x, y, z },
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
            .toggle(if automatic { "enableAuto" } else { "enable" }, true)?;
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
            state.location = Some(toolbox_plugin::library::Position { x, y, z });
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
                            location: toolbox_plugin::library::Position { x, y, z },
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
    Ok(port)
}
struct Drop {
    location: toolbox_plugin::library::Position,
    priority: u64,
}
struct LootState {
    location: Option<toolbox_plugin::library::Position>,
    items: IndexMap<u64, Drop>,
    timeout: Option<u64>,
}
struct Looter {
    runtime: Runtime,
    owner: Owner,
    model: Arc<toolbox_plugin::game_model::Model>,
    settings: Arc<toolbox_plugin::settings::Settings>,
    state: Mutex<LootState>,
}
impl Looter {
    fn number(&self, key: &str) -> f64 {
        let cfg = self.settings.data_shared();
        cfg.get(key)
            .map(toolbox_plugin::js_number::number)
            .unwrap_or(f64::NAN)
    }
    fn schedule(self: &Arc<Self>, delay: f64, tracked: bool) -> Result<()> {
        let weak = Arc::downgrade(self);
        let id = self.runtime.clone().timer(
            &self.owner,
            toolbox_plugin::js_number::timeout(delay),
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
                toolbox_plugin::library::dist_3d(location, *target) <= self.number("radius")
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
toolbox_plugin::export!("auto-loot", toolbox_plugin_auto_loot, install);
