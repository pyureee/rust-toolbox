use crate::{
    chat::Chat,
    game::GameState,
    game_model::Model,
    library_state::Library,
    ports::{Millis, Port, Services},
    runtime::{Owner, Runtime},
    settings::Settings,
};
use anyhow::{Context as _, Result};
use runtime::{Context, Host, V};
use serde_json::{json, Value};
use std::sync::{
    atomic::{AtomicBool, AtomicU64, Ordering},
    Arc, LazyLock, Mutex, OnceLock,
};
use toolbox_core::Dispatch;
static DATA: LazyLock<Value> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../../assets/tera-guide/data.json"))
        .expect("compiled guide data")
});
fn data() -> &'static Value {
    &DATA
}
pub(crate) fn defaults() -> Value {
    let mut value = data()["defaults"].clone();
    value["enabled"] = json!(false);
    value
}
pub(crate) fn migrate_settings(from: f64, mut settings: Value) -> Result<Value> {
    if from < 1.12 {
        if let Some(entries) = settings["dungeons"].as_array() {
            let mut values = serde_json::Map::new();
            for entry in entries {
                let mut entry = entry.clone();
                if let Some(id) = entry.get("id").cloned() {
                    entry.as_object_mut().unwrap().remove("id");
                    let key = id
                        .as_str()
                        .map(str::to_owned)
                        .unwrap_or_else(|| id.to_string());
                    values.insert(key, entry);
                }
            }
            settings["dungeons"] = Value::Object(values);
        }
    }
    if from < 1.14 {
        settings["debug"] = defaults()["debug"].clone();
    }
    if from < 1.15 {
        if let Some(enabled) = settings.get("speaks").cloned() {
            settings["speech"]["enabled"] = enabled;
        }
        if let Some(rate) = settings.get("rate").cloned() {
            let rate = crate::js_number::number(&rate).trunc();
            settings["speech"]["rate"] = json!(rate);
        }
    }
    let mut base = defaults();
    for (key, value) in settings
        .as_object()
        .context("Guide settings must be an object")?
    {
        base[key] = value.clone();
    }
    Ok(base)
}
fn packet_version(name: &str, patch: u32) -> u32 {
    match name {
        "C_CONFIRM_UPDATE_NOTIFICATION" => 0,
        "C_ADMIN"
        | "S_PARTY_MARKER"
        | "S_QUEST_BALLOON"
        | "S_ANNOUNCE_UPDATE_NOTIFICATION"
        | "S_RP_SKILL_POLISHING_LIST" => 1,
        "S_ACTION_STAGE" => 9,
        "S_ACTION_END" => 5,
        "S_ABNORMALITY_BEGIN" => {
            if patch <= 106 {
                4
            } else {
                5
            }
        }
        "S_ABNORMALITY_END" => 1,
        "S_ABNORMALITY_REFRESH" => 2,
        "S_BOSS_GAGE_INFO" => 3,
        "S_SPAWN_NPC" => {
            if patch <= 100 {
                11
            } else {
                12
            }
        }
        "S_DESPAWN_NPC" => 3,
        "S_DUNGEON_EVENT_MESSAGE" | "S_NPC_STATUS" => 2,
        "S_CHAT" => {
            if patch <= 100 {
                3
            } else {
                4
            }
        }
        "S_SPAWN_DROPITEM" => {
            if patch == 92 {
                8
            } else {
                9
            }
        }
        "S_DESPAWN_DROPITEM" => 4,
        "S_SPAWN_COLLECTION" => 4,
        _ => 2,
    }
}
fn system_culture() -> String {
    static CULTURE: OnceLock<String> = OnceLock::new();
    CULTURE
        .get_or_init(|| {
            #[cfg(windows)]
            unsafe {
                use windows::Win32::Globalization::{GetSystemDefaultUILanguage, LCIDToLocaleName};
                let mut buffer = [0u16; 85];
                let count =
                    LCIDToLocaleName(GetSystemDefaultUILanguage() as u32, Some(&mut buffer), 0);
                if count > 0 {
                    return String::from_utf16_lossy(&buffer[..count as usize - 1]);
                }
            }
            "en-US".into()
        })
        .clone()
}
struct Engine {
    context: Mutex<Context>,
    runtime: Runtime,
    owner: Owner,
    settings: Arc<Settings>,
    last_settings_rev: AtomicU64,
    reloading: AtomicBool,
    pending_restore: Mutex<Option<(bool, String)>>,
    library: Arc<Library>,
    model: Arc<Model>,
    game: Arc<GameState>,
    chat: Arc<Chat>,
    clock: Millis,
    patch: u32,
    protocol: u32,
    server_name: String,
    speech: speech::Speech,
    names: Mutex<Option<names::Names>>,
}
impl Engine {
    fn host<'a>(self: &Arc<Self>, dispatch: &'a mut Dispatch) -> Host<'a> {
        let language = match self.game.snapshot().language.unwrap_or(0) {
            1 => "kr",
            3 => "jp",
            4 => "de",
            5 => "fr",
            7 => "tw",
            8 => "ru",
            _ => "en",
        };
        let language = if language == "en" {
            let culture = system_culture();
            culture.split('-').next().unwrap_or("en").to_string()
        } else {
            language.into()
        };
        Host {
            engine: Arc::downgrade(self),
            dispatch,
            runtime: self.runtime.clone(),
            owner: self.owner.clone(),
            settings: self.settings.clone(),
            library: self.library.clone(),
            model: self.model.clone(),
            chat: self.chat.clone(),
            now: (self.clock)(),
            patch: self.patch,
            protocol: self.protocol,
            server_name: self.server_name.clone(),
            language,
        }
    }
    fn run(
        self: &Arc<Self>,
        dispatch: &mut Dispatch,
        callback: impl FnOnce(&mut Context, &mut Host<'_>) -> Result<V>,
    ) -> Result<V> {
        let mut ctx = self.context.lock().unwrap();
        ctx.begin();
        let mut host = self.host(dispatch);
        let result = callback(&mut ctx, &mut host);
        ctx.core.event_depth = 0;
        let commands = std::mem::take(&mut ctx.core.pending_commands);
        if let Some(rev) = ctx.core.settings_flushed_rev.take() {
            self.last_settings_rev.store(rev, Ordering::Release);
        }
        ctx.collect_if_needed();
        drop(ctx);
        for command in commands {
            let args = crate::commands::parse_args(&command)?;
            host.runtime.clone().execute(host.dispatch, &args)?;
        }
        result
    }
    fn clear(self: &Arc<Self>, dispatch: &mut Dispatch) -> Result<()> {
        self.run(dispatch, |ctx, host| {
            ctx.clear_guide(host)?;
            Ok(V::Undefined)
        })?;
        Ok(())
    }
    fn end_game(self: &Arc<Self>, dispatch: &mut Dispatch) -> Result<()> {
        self.run(dispatch, |ctx, host| {
            ctx.reset_enabled(host)?;
            Ok(V::Undefined)
        })?;
        Ok(())
    }
}
pub(crate) fn install(
    runtime: &mut Runtime,
    owner: &Owner,
    dispatch: &mut Dispatch,
    chat: Arc<Chat>,
    clock: Millis,
    services: &Services,
) -> Result<Port> {
    let settings = services.settings.get("tera-guide")?;
    settings.change("enabled", json!(false), true)?;
    let initial_rev = settings.revision();
    let library = services
        .library
        .lock()
        .unwrap()
        .clone()
        .context("Guide Core requires native Library")?;
    let model = services
        .model
        .clone()
        .context("Guide requires native game state")?;
    model.initialize(dispatch, "inventory")?;
    model.initialize(dispatch, "party")?;
    model.initialize(dispatch, "me.abnormalities")?;
    let initial_zone = model.me.snapshot()["zone"].as_u64();
    let engine = Arc::new(Engine {
        context: Mutex::new(Context::default()),
        runtime: runtime.clone(),
        owner: owner.clone(),
        settings: settings.clone(),
        last_settings_rev: AtomicU64::new(initial_rev),
        reloading: AtomicBool::new(false),
        pending_restore: Mutex::new(None),
        library,
        model,
        game: services.game.clone(),
        chat,
        clock,
        patch: dispatch.major_patch_version,
        protocol: dispatch.protocol_version,
        server_name: services
            .client
            .as_ref()
            .map(|client| client.server_name.clone())
            .unwrap_or_default(),
        speech: speech::Speech::new(
            services
                .client
                .as_ref()
                .is_some_and(|client| client.game_pid != 0),
        ),
        names: Mutex::new(names::Names::start(services, owner).unwrap_or(None)),
    });
    #[cfg(feature="memory-profile")]
    crate::memory_profile::register(&engine);
    engine.run(dispatch, |ctx, host| {
        ctx.initialize(host)?;
        Ok(V::Undefined)
    })?;
    for (signal, module) in [
        ("game.enter_game", "core/game/enter_game"),
        ("game.me.change_zone", "core/game/me/change_zone"),
        ("game.me.die", "core/game/me/die"),
        ("game.me.resurrect", "core/game/me/resurrect"),
    ] {
        let weak = Arc::downgrade(&engine);
        runtime.on(owner, signal, false, move |_, dispatch, args| {
            if let Some(engine) = weak.upgrade() {
                engine.run(dispatch, |ctx, host| {
                    if signal == "game.enter_game" {
                        ctx.reset_enabled(host)?;
                    }
                    let function = ctx.require_module(host, module)?;
                    let mut values = vec![V::host("deps")];
                    values.extend(
                        args.as_array()
                            .into_iter()
                            .flatten()
                            .map(|value| ctx.from_json(value)),
                    );
                    ctx.call(host, function, values, ctx.global)
                })?;
            }
            Ok(())
        })?;
    }
    {
        let weak = Arc::downgrade(&engine);
        runtime.on(owner, "toolbox.before_reload.tera-guide", false, move |_, _, _| {
            if let Some(engine) = weak.upgrade() {
                engine.reloading.store(true, Ordering::Release);
            }
            Ok(())
        })?;
    }
    for signal in ["game.leave_game", "toolbox.before_unload.tera-guide"] {
        let weak = Arc::downgrade(&engine);
        runtime.on(owner, signal, false, move |_, dispatch, _| {
            if let Some(engine) = weak.upgrade() {
                if signal == "toolbox.before_unload.tera-guide"
                    && engine.reloading.load(Ordering::Acquire)
                {
                    engine.clear(dispatch)?;
                } else {
                    engine.end_game(dispatch)?;
                }
            }
            Ok(())
        })?;
    }
    let weak = Arc::downgrade(&engine);
    runtime.register_command(owner, &["guide"], move |_, dispatch, args| {
        if let Some(engine) = weak.upgrade() {
            engine.run(dispatch, |ctx, host| {
                ctx.execute_command(host, args)?;
                Ok(V::Undefined)
            })?;
        }
        Ok(Value::Null)
    })?;
    if let Some(zone) = initial_zone {
        engine.run(dispatch, |ctx, host| {
            ctx.load_guide(host, zone.to_string(), false)?;
            Ok(V::Undefined)
        })?;
    }
    let polled = engine.clone();
    let names_done = std::sync::atomic::AtomicBool::new(false);
    let poll = Arc::new(move |dispatch: &mut Dispatch| -> Result<()> {
        if let Some((enabled, zone)) = polled.pending_restore.lock().unwrap().take() {
            polled.settings.change("enabled", json!(enabled), false)?;
            let rev = polled.settings.revision();
            polled.last_settings_rev.store(rev, Ordering::Release);
            polled.run(dispatch, |ctx, host| {
                ctx.apply_settings_json(&host.settings.data_shared())?;
                ctx.ensure_dungeons()?;
                ctx.refresh_language(host)?;
                if !zone.is_empty() {
                    ctx.load_guide(host, zone, false)?;
                }
                Ok(V::Undefined)
            })?;
        }
        let rev = polled.settings.revision();
        if polled.last_settings_rev.load(Ordering::Acquire) != rev {
            polled.last_settings_rev.store(rev, Ordering::Release);
            polled.run(dispatch, |ctx, host| {
                ctx.sync_external_settings(host)?;
                Ok(V::Undefined)
            })?;
        }
        if names_done.load(std::sync::atomic::Ordering::Relaxed) {
            return Ok(());
        }
        let result = {
            let mut pending = polled.names.lock().unwrap();
            match pending.as_mut() {
                Some(names) => match names.poll() {
                    Ok(Some(result)) => {
                        pending.take();
                        Some(result)
                    }
                    Ok(None) => None,
                    Err(_) => {
                        pending.take();
                        Some(vec![])
                    }
                },
                None => Some(vec![]),
            }
        };
        if let Some(names) = result {
            names_done.store(true, std::sync::atomic::Ordering::Relaxed);
            if !names.is_empty() {
                polled.run(dispatch, |ctx, host| {
                    ctx.apply_names(host, names)?;
                    Ok(V::Undefined)
                })?;
            }
        }
        Ok(())
    });
    let cleanup = engine.clone();
    let saved = engine.clone();
    let restored = engine;
    Ok(Port {
        owner: owner.clone(),
        settings: Some(settings),
        save: true,
        cleanup: Some(Arc::new(move || {
            cleanup.speech.clear();
            cleanup.names.lock().unwrap().take();
            let mut ctx = cleanup.context.lock().unwrap();
            for (timer, _) in ctx.core.timers.drain() {
                cleanup.runtime.clone().cancel_timer(timer);
            } /* zone hooks are cleared by the before-unload event, then the parent owner drops */
        })),
        poll: Some(poll),
        save_state: Some(Arc::new(move || {
            let ctx = saved.context.lock().unwrap();
            let enabled = ctx.own(&ctx.core.settings, "enabled").truthy();
            json!({"enabled": enabled, "zone": ctx.core.zone})
        })),
        restore_state: Some(Arc::new(move |value| {
            let enabled = value["enabled"].as_bool().unwrap_or(false);
            let zone = value["zone"].as_str().unwrap_or("").to_owned();
            if enabled || !zone.is_empty() {
                *restored.pending_restore.lock().unwrap() = Some((enabled, zone));
            }
        })),
    })
}

#[cfg(feature="memory-profile")]
impl crate::memory_profile::Source for Engine {
    fn memory_stats(&self)->Value{
        let ctx=self.context.lock().unwrap();
        let (arena_capacity, free_capacity, bytes) = ctx.arena_allocation();
        json!({"kind":"tera_guide","enabled":ctx.own(&ctx.core.settings,"enabled").truthy(),"loaded":ctx.core.loaded,"zone":ctx.core.zone,
            "arena_live_nodes":ctx.arena_live(),"owned_timers":ctx.core.timers.len(),"registered_hooks":ctx.core.hooks.len(),
            "arena_capacity":arena_capacity,"free_list_capacity":free_capacity,"estimated_heap":bytes.json(),
            "limits":"Arena containers and constant JSON only. Shared value strings and Windows speech resources are excluded."})
    }
}
