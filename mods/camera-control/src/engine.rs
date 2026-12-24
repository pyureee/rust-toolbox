use crate::{ID, SHAKE};
use anyhow::Result;
use serde_json::{json, Value};
use std::{
    path::Path,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex,
    },
};
use toolbox_plugin::{
    chat::Chat,
    game::Event,
    ports::{Millis, Port, Services},
    runtime::{Owner, Runtime},
    settings::Settings,
    Dispatch, FieldValue, HookOptions,
};

/// The game sets its own camera while it loads, so this comes after it.
const APPLY_DELAY: u64 = 1000;

struct Camera {
    settings: Arc<Settings>,
    runtime: Runtime,
    owner: Owner,
    /// My character, and whether it is dead.
    me: Mutex<(u64, bool)>,
    /// The settings that the game has.
    revision: AtomicU64,
}
impl Camera {
    fn apply_soon(self: &Arc<Self>) {
        let camera = Arc::downgrade(self);
        // It only fails once the mod is unloaded.
        let _ = self.runtime.clone().timer(&self.owner, APPLY_DELAY, None, move |_, dispatch, _| {
            camera.upgrade().map_or(Ok(()), |camera| camera.apply(dispatch))
        });
    }
    fn apply(&self, dispatch: &mut Dispatch) -> Result<()> {
        let settings = self.settings.data_shared();
        self.runtime.clone().emit(
            dispatch,
            SHAKE,
            &json!({"enabled":settings["shakeEnabled"],"power":settings["shakePower"],"speed":settings["shakeSpeed"]}),
        );
        if settings["fovEnabled"] == true {
            let value = settings["fovValue"].as_f64().unwrap_or(71.0);
            dispatch.send("S_STEER_DEBUG_COMMAND", 1, &json!({"command":format!("fov {value}")}))?;
        }
        if settings["distanceEnabled"] == true {
            // Like JavaScript writes a number into these fields, also one that only the command allows.
            let distance = settings["distanceValue"].as_f64().unwrap_or(170.0).trunc().rem_euclid(4294967296.0) as u32;
            dispatch.send("S_DUNGEON_CAMERA_SET", 1, &json!({"enabled":true,"default":distance,"max":distance}))?;
        }
        Ok(())
    }
}

pub(crate) fn install(
    _root: &Path,
    runtime: &mut Runtime,
    owner: &Owner,
    dispatch: &mut Dispatch,
    chat: Arc<Chat>,
    _clock: Millis,
    services: &Services,
) -> Result<Port> {
    let settings = services.settings.get(ID)?;
    let camera = Arc::new(Camera {
        revision: AtomicU64::new(settings.revision()),
        settings: settings.clone(),
        runtime: runtime.clone(),
        owner: owner.clone(),
        me: Default::default(),
    });
    let loaded = Arc::downgrade(&camera);
    services.game.subscribe(Arc::new(move |event, _| {
        if let Some(camera) = loaded.upgrade().filter(|_| event == Event::LeaveLoadingScreen) {
            camera.me.lock().unwrap().1 = false;
            camera.apply_soon();
        }
    }));
    // The game puts its own camera back when you die or revive, and reviving nearby has no
    // loading screen.
    for name in ["S_SPAWN_ME", "S_CREATURE_LIFE"] {
        if dispatch.opcode_for_name(name).is_none() || dispatch.definition_source(name, 3).is_err() {
            continue;
        }
        let camera = camera.clone();
        let mut options = HookOptions::default();
        options.filter.silenced = None;
        runtime.hook_parsed_readonly(owner, dispatch, name, 3, options, move |_, event, _, _| {
            let (Some(FieldValue::UInt64(id)), Some(FieldValue::Bool(alive))) = (event.get("gameId"), event.get("alive"))
            else {
                return None;
            };
            let mut me = camera.me.lock().unwrap();
            if name == "S_SPAWN_ME" {
                me.0 = *id;
            } else if me.0 != *id {
                return None;
            }
            if me.1 == *alive {
                me.1 = !alive;
                drop(me);
                camera.apply_soon();
            }
            None
        })?;
    }
    // What the server says about the camera would undo the settings.
    for (event, key) in [("S_STEER_DEBUG_COMMAND", "fovEnabled"), ("S_DUNGEON_CAMERA_SET", "distanceEnabled")] {
        let settings = settings.clone();
        runtime.hook_event(owner, dispatch, event, HookOptions::default(), move |_, _| {
            settings.enabled(key).then_some(false)
        })?;
    }
    let prefix = services.label(ID, "Camera Control");
    let changed = settings.clone();
    runtime.register_command(owner, &["camera"], move |_, dispatch, args| {
        match crate::command(&*changed, args)? {
            Some(message) => chat.message(dispatch, Some(&prefix), &message)?,
            None => return Ok(json!({"show_settings":ID})),
        }
        Ok(Value::Null)
    })?;
    let poll = move |dispatch: &mut Dispatch| {
        let revision = camera.settings.revision();
        if camera.revision.swap(revision, Ordering::Relaxed) == revision {
            return Ok(());
        }
        camera.apply(dispatch)
    };
    Ok(Port { settings: Some(settings), poll: Some(Arc::new(poll)), ..Port::new(owner) })
}
