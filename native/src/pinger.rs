use crate::{
    chat::Chat,
    packet,
    ports::{Millis, Port, Services},
    runtime::{Owner, Runtime},
};
use anyhow::Result;
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use toolbox_core::{Dispatch, HookOptions, ParsedHookOutcome, RawHookOutcome};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

const DISPLAY_TTL: Duration = Duration::from_secs(3);
static NEXT_DISPLAY_ID: AtomicU64 = AtomicU64::new(1);
static DISPLAY_SAMPLE: Mutex<Option<(u64, u64, Instant)>> = Mutex::new(None);

pub(crate) fn display_ping_ms() -> Option<u64> {
    let sample = *DISPLAY_SAMPLE.lock().ok()?;
    sample.and_then(|(_, value, at)| (Instant::now().saturating_duration_since(at) < DISPLAY_TTL).then_some(value))
}

struct State {
    enabled: bool,
    joined: bool,
    awaiting: bool,
    last: u64,
    timer: Option<u64>,
    destroyed: bool,
}
struct Pinger {
    display_id: u64,
    state: Mutex<State>,
    runtime: Runtime,
    owner: Owner,
    clock: Millis,
}
pub(crate) fn install(
    runtime: &mut Runtime,
    owner: &Owner,
    dispatch: &mut Dispatch,
    chat: Arc<Chat>,
    clock: Millis,
    services: &Services,
) -> Result<Port> {
    let settings = services.settings.get("pinger.js")?;
    let source = Arc::new(Pinger {
        display_id: NEXT_DISPLAY_ID.fetch_add(1, Ordering::Relaxed),
        state: Mutex::new(State {
            enabled: settings.enabled("enabled"),
            joined: false,
            awaiting: false,
            last: 0,
            timer: None,
            destroyed: false,
        }),
        runtime: runtime.clone(),
        owner: owner.clone(),
        clock,
    });
    let engine = source.clone();
    runtime.hook_raw(
        owner,
        dispatch,
        "S_LOGIN",
        HookOptions::default(),
        move |_, _, _, _, _, _| {
            {
                let mut state = engine.state.lock().unwrap();
                state.joined = false;
                state.awaiting = false;
            }
            engine.clear_display();
            engine.clear();
            RawHookOutcome::Pass
        },
    )?;
    let engine = source.clone();
    runtime.hook_raw(
        owner,
        dispatch,
        "S_SPAWN_ME",
        HookOptions::default(),
        move |dispatch, _, _, _, _, _| {
            let join = {
                let mut state = engine.state.lock().unwrap();
                if state.joined || state.destroyed {
                    false
                } else {
                    state.joined = true;
                    true
                }
            };
            if join {
                let _ = packet::send(
                    dispatch,
                    "S_JOIN_PRIVATE_CHANNEL",
                    2,
                    json!({"index":6,"channelId":-3,"unk":[],"name":"Ping"}),
                );
                let _ = engine.start(dispatch);
            }
            RawHookOutcome::Pass
        },
    )?;
    for name in ["S_JOIN_PRIVATE_CHANNEL", "C_LEAVE_PRIVATE_CHANNEL"] {
        runtime.hook_parsed(
            owner,
            dispatch,
            name,
            if name.starts_with('S') { 2 } else { 1 },
            HookOptions::default(),
            |_, event, _, _| {
                if event.get("index").map(crate::game_model::value) == Some(json!(6)) {
                    ParsedHookOutcome::Silenced
                } else {
                    ParsedHookOutcome::Pass
                }
            },
        )?;
    }
    runtime.hook_parsed(
        owner,
        dispatch,
        "C_REQUEST_PRIVATE_CHANNEL_INFO",
        2,
        HookOptions::default(),
        |dispatch, event, _, _| {
            if event.get("channelId").map(crate::game_model::value) == Some(json!(-3)) {
                let _ = packet::send(
                    dispatch,
                    "S_REQUEST_PRIVATE_CHANNEL_INFO",
                    2,
                    json!({"owner":true,"password":0,"members":[],"friends":[]}),
                );
                ParsedHookOutcome::Silenced
            } else {
                ParsedHookOutcome::Pass
            }
        },
    )?;
    runtime.hook_parsed(
        owner,
        dispatch,
        "C_CHAT",
        1,
        HookOptions {
            order: -100.0,
            ..Default::default()
        },
        |_, event, _, _| {
            if event.get("channel").map(crate::game_model::value) == Some(json!(17)) {
                ParsedHookOutcome::Silenced
            } else {
                ParsedHookOutcome::Pass
            }
        },
    )?;
    runtime.hook_raw(
        owner,
        dispatch,
        "C_REQUEST_GAMESTAT_PING",
        HookOptions::default(),
        |_, _, _, _, _, _| RawHookOutcome::Silenced,
    )?;
    let engine = source.clone();
    runtime.hook_raw(owner,dispatch,"S_RESPONSE_GAMESTAT_PONG",HookOptions{order:-9999.0,..Default::default()},move|dispatch,_,_,_,_,_|{let last={let mut state=engine.state.lock().unwrap();if !state.enabled||!state.awaiting{return RawHookOutcome::Pass;}state.awaiting=false;state.last};let round_trip=i128::from((engine.clock)())-i128::from(last);engine.publish_display(round_trip);let color=if round_trip<70{"00FF00"}else if round_trip<100{"CCFF33"}else if round_trip<200{"FFFF00"}else{"FF0000"};let _=packet::send(dispatch,"S_PRIVATE_CHAT",1,json!({"channel":-3,"authorID":0,"authorName":"","message":format!("<font color=\"#{color}\"> {round_trip} ms</font>")}));let _=engine.schedule((1000-round_trip).max(0)as f64);RawHookOutcome::Silenced})?;
    let prefix = services
        .labels
        .get("pinger.js")
        .cloned()
        .filter(|name| !name.is_empty())
        .unwrap_or("pinger.js".into());
    let engine = source.clone();
    runtime.register_command(owner, &["pinger"], move |_, dispatch, _| {
        let enabled = settings.toggle("enabled", true)?;
        engine.state.lock().unwrap().enabled = enabled;
        if enabled {
            engine.start(dispatch)?;
        } else {
            engine.stop();
        }
        chat.message(
            dispatch,
            Some(&prefix),
            if enabled {
                "Pinger enabled."
            } else {
                "Pinger disabled."
            },
        )?;
        Ok(Value::Null)
    })?;
    let engine = source.clone();
    runtime.on(owner, "game.leave_game", false, move |_, _, _| {
        engine.state.lock().unwrap().joined = false;
        engine.stop();
        Ok(())
    })?;
    let saved = source.clone();
    let restored = source.clone();
    Ok(Port {
        owner: owner.clone(),
        settings: None,
        save: false,
        cleanup: Some(Arc::new(move || {
            source.state.lock().unwrap().destroyed = true;
            source.stop();
        })),
        poll: None,
        save_state: Some(Arc::new(move || {
            let state = saved.state.lock().unwrap();
            json!({"enabled": state.enabled, "joined": state.joined, "last": state.last})
        })),
        restore_state: Some(Arc::new(move |value| {
            let mut state = restored.state.lock().unwrap();
            state.enabled = value["enabled"].as_bool().unwrap_or(true);
            state.joined = value["joined"].as_bool().unwrap_or(false);
            state.last = value["last"].as_u64().unwrap_or(0);
        })),
    })
}
impl Pinger {
    fn publish_display(&self, sample: i128) {
        if let Ok(value) = u64::try_from(sample) {
            if let Ok(mut slot) = DISPLAY_SAMPLE.lock() {
                *slot = Some((self.display_id, value, Instant::now()));
            }
        }
    }
    fn clear_display(&self) {
        if let Ok(mut slot) = DISPLAY_SAMPLE.lock() {
            if slot.is_some_and(|(id, _, _)| id == self.display_id) {
                *slot = None;
            }
        }
    }
    fn clear(&self) {
        if let Some(timer) = self.state.lock().unwrap().timer.take() {
            self.runtime.clone().cancel_timer(timer);
        }
    }
    fn stop(&self) {
        self.clear_display();
        self.state.lock().unwrap().awaiting = false;
        self.clear();
    }
    fn ready(&self) -> bool {
        let state = self.state.lock().unwrap();
        state.enabled && state.joined && !state.destroyed
    }
    fn schedule(self: &Arc<Self>, delay: f64) -> Result<()> {
        self.clear();
        if !self.ready() {
            return Ok(());
        }
        let weak = Arc::downgrade(self);
        let timer = self.runtime.clone().timer(
            &self.owner,
            crate::js_number::timeout(delay.max(0.0)),
            None,
            move |_, dispatch, _| {
                if let Some(engine) = weak.upgrade() {
                    engine.send(dispatch)?;
                }
                Ok(())
            },
        )?;
        self.state.lock().unwrap().timer = Some(timer);
        Ok(())
    }
    fn send(self: &Arc<Self>, dispatch: &mut Dispatch) -> Result<()> {
        self.state.lock().unwrap().timer = None;
        if !self.ready() {
            return Ok(());
        }
        {
            let mut state = self.state.lock().unwrap();
            state.last = (self.clock)();
            state.awaiting = true;
        }
        packet::send(dispatch, "C_REQUEST_GAMESTAT_PING", 1, json!({}))?;
        self.schedule(24000.0)
    }
    fn start(self: &Arc<Self>, dispatch: &mut Dispatch) -> Result<()> {
        if !self.ready() {
            return Ok(());
        }
        self.state.lock().unwrap().awaiting = false;
        self.clear();
        self.send(dispatch)
    }
}
