//! Box Opener: opens a whole stack of boxes, or uses a stack of items, in one go.
use toolbox_plugin::{
    chat::Chat,
    game_model::{Container, Model},
    packet,
    ports::{Millis, Port, Services},
    runtime::{Owner, Runtime},
};
use anyhow::{Context, Result};
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
};
use toolbox_plugin::{Dispatch, FieldValue, HookOptions, Name, ParsedHookOutcome, RawHookOutcome};
struct State {
    hooks: Vec<u64>,
    enabled: bool,
    box_event: Option<BTreeMap<Name, FieldValue>>,
    gacha: bool,
    contract: Value,
    looting: bool,
    location: Option<(Option<FieldValue>, Option<FieldValue>)>,
    timer: Option<u64>,
    delay: f64,
    use_delay: bool,
    opened: u64,
    used: u64,
    started: Option<u64>,
    scanning: bool,
}
pub struct Boxes {
    state: Mutex<State>,
    runtime: Runtime,
    owner: Owner,
    model: Arc<Model>,
    chat: Arc<Chat>,
    prefix: String,
    major: u32,
    clock: Millis,
}
fn install(
    _root: &std::path::Path,
    runtime: &mut Runtime,
    owner: &Owner,
    dispatch: &mut Dispatch,
    chat: Arc<Chat>,
    clock: Millis,
    services: &Services,
) -> Result<Port> {
    let model = services
        .model
        .clone()
        .context("Box Opener requires native game state")?;
    model.initialize(dispatch, "inventory")?;
    let prefix = services
        .labels
        .get("generic-box-opener-item-user")
        .cloned()
        .filter(|prefix| !prefix.is_empty())
        .unwrap_or("Box".into());
    let source = Arc::new(Boxes {
        state: Mutex::new(State {
            hooks: vec![],
            enabled: false,
            box_event: None,
            gacha: false,
            contract: json!(0),
            looting: false,
            location: None,
            timer: None,
            delay: 5500.0,
            use_delay: false,
            opened: 0,
            used: 0,
            started: None,
            scanning: false,
        }),
        runtime: runtime.clone(),
        owner: owner.clone(),
        model,
        chat,
        prefix,
        major: dispatch.major_patch_version(),
        clock,
    });
    let engine = source.clone();
    runtime.register_command(owner, &["box"], move |_, dispatch, _| {
        let begin = {
            let mut state = engine.state.lock().unwrap();
            if !state.enabled && !state.scanning {
                state.scanning = true;
                true
            } else {
                false
            }
        };
        if begin {
            engine.load(dispatch)?;
            engine.message(
                dispatch,
                "Please normally open a box now and the script will continue opening it",
            )?;
        } else {
            engine.stop(dispatch)?;
        }
        Ok(Value::Null)
    })?;
    let engine = source.clone();
    runtime.register_command(owner, &["boxdelay"], move |_, dispatch, args| {
        let response = {
            let mut state = engine.state.lock().unwrap();
            if args.first().is_some_and(|value| value == "0") {
                state.use_delay = false;
                state.delay = 5500.0;
                "Turning OFF minimum box opening delay, enjoy the speed".into()
            } else if args
                .first()
                .is_some_and(|value| !toolbox_plugin::js_number::number_string(value).is_nan())
            {
                state.use_delay = true;
                state.delay = toolbox_plugin::js_number::parse_int(&args[0], None);
                format!(
                    "Minimum box opening delay is set to: {} sec",
                    toolbox_plugin::js_number::display(state.delay / 1000.0)
                )
            } else {
                format!(
                    "Minimum box opening delay is set to: {}",
                    if state.use_delay {
                        format!("{} sec", toolbox_plugin::js_number::display(state.delay / 1000.0))
                    } else {
                        "no delay".into()
                    }
                )
            }
        };
        engine.message(dispatch, &response)?;
        Ok(Value::Null)
    })?;
    let engine = source.clone();
    let loc_fields = dispatch
        .flat_layout("C_PLAYER_LOCATION", Some(5))
        .ok()
        .flatten()
        .and_then(|layout| Some((layout.field("loc")?, layout.field("w")?)));
    runtime.hook_lazy_readonly(
        owner,
        dispatch,
        "C_PLAYER_LOCATION",
        5,
        HookOptions::default(),
        move |dispatch, view, _, _| {
            let pair = match (loc_fields, view.flat()) {
                (Some((f_loc, f_w)), Some(reader)) => {
                    (reader.read_field(f_loc), reader.read_field(f_w))
                }
                _ => match view.parsed(dispatch) {
                    Ok(event) => (event.get("loc").cloned(), event.get("w").cloned()),
                    Err(_) => return None,
                },
            };
            engine.state.lock().unwrap().location = Some(pair);
            None
        },
    )?;
    let engine = source.clone();
    runtime.on(owner, "game.inventory.update", false, move |_, _, _| {
        let mut state = engine.state.lock().unwrap();
        if state.enabled {
            state.looting = false;
        }
        Ok(())
    })?;
    Ok(Port {
        owner: owner.clone(),
        settings: None,
        save: false,
        cleanup: Some(Arc::new(move || {
            let _ = &source;
        })),
        poll: None,
        save_state: None,
        restore_state: None,
    })
}
impl Boxes {
    fn message(&self, dispatch: &mut Dispatch, message: &str) -> Result<()> {
        self.chat.message(dispatch, Some(&self.prefix), message)
    }
    fn remember(&self, id: u64) {
        self.state.lock().unwrap().hooks.push(id);
    }
    fn schedule(self: &Arc<Self>, delay: f64) -> Result<()> {
        let weak = Arc::downgrade(self);
        let timer = self.runtime.clone().timer(
            &self.owner,
            toolbox_plugin::js_number::timeout(delay),
            None,
            move |_, dispatch, _| {
                if let Some(source) = weak.upgrade() {
                    source.open(dispatch)?;
                }
                Ok(())
            },
        )?;
        self.state.lock().unwrap().timer = Some(timer);
        Ok(())
    }
    fn load(self: &Arc<Self>, dispatch: &mut Dispatch) -> Result<()> {
        let source = self.clone();
        let id = self.runtime.clone().hook_parsed(
            &self.owner,
            dispatch,
            "C_USE_ITEM",
            3,
            HookOptions::default(),
            move |dispatch, event, _, _| {
                let start = {
                    let mut state = source.state.lock().unwrap();
                    if state.gacha {
                        return ParsedHookOutcome::Silenced;
                    }
                    if !state.scanning {
                        return ParsedHookOutcome::Pass;
                    }
                    let mut box_event = event.clone();
                    box_event.insert("dbid".into(), FieldValue::UInt64(0));
                    state.box_event = Some(box_event);
                    state.scanning = false;
                    state.started = Some((source.clock)());
                    state.enabled = true;
                    (state.delay, state.use_delay)
                };
                let item = event
                    .get("id")
                    .map(toolbox_plugin::game_model::value)
                    .unwrap_or(Value::Null);
                let delay = if start.1 {
                    format!(
                        "a minimum {} sec delay",
                        toolbox_plugin::js_number::display(start.0 / 1000.0)
                    )
                } else {
                    "no delay".into()
                };
                let _ = source.message(
                    dispatch,
                    &format!("Box set to: {item}, proceeding to auto-open it with {delay}"),
                );
                let _ = source.schedule(start.0);
                ParsedHookOutcome::Pass
            },
        )?;
        self.remember(id);
        let source = self.clone();
        let id = self.runtime.clone().hook_raw(
            &self.owner,
            dispatch,
            "S_SYSTEM_MESSAGE_LOOT_ITEM",
            HookOptions::default(),
            move |dispatch, _, _, _, _, _| {
                let immediate = {
                    let mut state = source.state.lock().unwrap();
                    if !state.gacha && !state.looting && state.box_event.is_some() {
                        state.looting = true;
                        !state.use_delay
                    } else {
                        false
                    }
                };
                if immediate {
                    source.cancel();
                    if let Err(error) = source.open(dispatch) {
                        source
                            .runtime
                            .record_error(format!("Box Opener: {error:#}"));
                    }
                }
                RawHookOutcome::Pass
            },
        )?;
        self.remember(id);
        let source = self.clone();
        let id = self.runtime.clone().hook_raw(
            &self.owner,
            dispatch,
            "S_GACHA_END",
            HookOptions::default(),
            move |_, _, _, _, _, _| {
                let action = {
                    let state = source.state.lock().unwrap();
                    (
                        state.box_event.is_some() && state.gacha,
                        state.use_delay,
                        state.delay,
                    )
                };
                if action.0 {
                    source.cancel();
                    if action.1 {
                        let _ = source.schedule(action.2);
                    } else {
                        let weak = Arc::downgrade(&source);
                        let _ = source.runtime.clone().timer(
                            &source.owner,
                            0,
                            None,
                            move |_, dispatch, _| {
                                if let Some(source) = weak.upgrade() {
                                    source.open(dispatch)?;
                                }
                                Ok(())
                            },
                        );
                    }
                }
                RawHookOutcome::Pass
            },
        )?;
        self.remember(id);
        let source = self.clone();
        let id = self.runtime.clone().hook_parsed(
            &self.owner,
            dispatch,
            "S_SYSTEM_MESSAGE",
            1,
            HookOptions::default(),
            move |dispatch, event, _, _| {
                let message = event.get("message").and_then(|value| {
                    if let FieldValue::String(value) = value {
                        Some(value)
                    } else {
                        None
                    }
                });
                if let Some(message) = message {
                    if dispatch.parse_system_message(message).is_ok_and(|message| {
                        [
                            "SMT_ITEM_MIX_NEED_METERIAL",
                            "SMT_CANT_CONVERT_NOW",
                            "SMT_GACHA_NO_MORE_ITEM_SHORT",
                            "SMT_NOTI_LEFT_LIMITED_GACHA_ITEM",
                            "SMT_GACHA_CANCEL",
                            "SMT_COMMON_NO_MORE_ITEM_TO_USE",
                        ]
                        .contains(&message.id.as_str())
                    }) {
                        let _ = source.message(dispatch, "Box can not be opened anymore, stopping");
                        let _ = source.stop(dispatch);
                    }
                }
                ParsedHookOutcome::Pass
            },
        )?;
        self.remember(id);
        if self.major >= 93 {
            let source = self.clone();
            let id = self.runtime.clone().hook_parsed(
                &self.owner,
                dispatch,
                "S_REQUEST_CONTRACT",
                if self.major > 107 { 2 } else { 1 },
                HookOptions::default(),
                move |dispatch, event, _, _| {
                    if event.get("type").map(toolbox_plugin::game_model::value) != Some(json!(53)) {
                        return ParsedHookOutcome::Pass;
                    }
                    let contract = event
                        .get("id")
                        .map(toolbox_plugin::game_model::value)
                        .unwrap_or(json!(0));
                    let engine = source.clone();
                    let _ = source.runtime.clone().hook_raw(
                        &source.owner,
                        dispatch,
                        "S_GACHA_START",
                        HookOptions {
                            once: true,
                            ..Default::default()
                        },
                        move |dispatch, _, _, _, _, _| {
                            {
                                let mut state = engine.state.lock().unwrap();
                                state.gacha = true;
                                state.contract = contract.clone();
                            }
                            if let Err(error) = engine.open(dispatch) {
                                engine
                                    .runtime
                                    .record_error(format!("Box Opener: {error:#}"));
                            }
                            RawHookOutcome::Silenced
                        },
                    );
                    ParsedHookOutcome::Silenced
                },
            )?;
            self.remember(id);
            let source = self.clone();
            let id = self.runtime.clone().hook_parsed(
                &self.owner,
                dispatch,
                "S_CANCEL_CONTRACT",
                1,
                HookOptions::default(),
                move |dispatch, event, _, _| {
                    let stop = {
                        let mut state = source.state.lock().unwrap();
                        if state.gacha
                            && event.get("type").map(toolbox_plugin::game_model::value) == Some(json!(53))
                        {
                            state.contract = json!(0);
                            true
                        } else {
                            false
                        }
                    };
                    if stop {
                        let _ = source.stop(dispatch);
                    }
                    ParsedHookOutcome::Pass
                },
            )?;
            self.remember(id);
        } else {
            let source = self.clone();
            let id=self.runtime.clone().hook_parsed(&self.owner,dispatch,"S_GACHA_START",1,HookOptions::default(),move|dispatch,event,_,_|{source.state.lock().unwrap().gacha=true;let _=packet::send(dispatch,"C_GACHA_TRY",1,json!({"id":event.get("id").map(toolbox_plugin::game_model::value).unwrap_or(Value::Null)}));ParsedHookOutcome::Pass})?;
            self.remember(id);
        }
        Ok(())
    }
    fn cancel(&self) {
        if let Some(timer) = self.state.lock().unwrap().timer {
            self.runtime.clone().cancel_timer(timer);
        }
    }
    fn open(self: &Arc<Self>, dispatch: &mut Dispatch) -> Result<()> {
        let (event, gacha, contract, location, delay, use_delay) = {
            let state = self.state.lock().unwrap();
            (
                state.box_event.clone().context("No box is selected")?,
                state.gacha,
                state.contract.clone(),
                state.location.clone(),
                state.delay,
                state.use_delay,
            )
        };
        let id = event
            .get("id")
            .map(toolbox_plugin::game_model::value)
            .and_then(|value| value.as_u64())
            .context("Invalid box item ID")?;
        if self.model.inventory.total(Container::All, &[id])? == 0 {
            self.message(dispatch, "You ran out of boxes, stopping")?;
            return self.stop(dispatch);
        }
        if self.major >= 93 && gacha {
            packet::send(
                dispatch,
                "C_GACHA_TRY",
                if self.major >= 99 { 2 } else { 1 },
                json!({"id":contract,"amount":1}),
            )?;
        } else {
            let (loc, w) = location.context("Player location is not available")?;
            let mut event = event;
            if let Some(value) = loc {
                event.insert("loc".into(), value);
            }
            if let Some(value) = w {
                event.insert("w".into(), value);
            }
            dispatch.write_message(true, "C_USE_ITEM", Some(3), &event)?;
            self.state.lock().unwrap().box_event = Some(event);
            if use_delay {
                self.state.lock().unwrap().used += 1;
            }
            if self.major >= 93 {
                self.schedule(delay)?;
            }
        }
        self.state.lock().unwrap().opened += 1;
        Ok(())
    }
    fn stop(&self, dispatch: &mut Dispatch) -> Result<()> {
        let hooks = self
            .state
            .lock()
            .unwrap()
            .hooks
            .drain(..)
            .collect::<Vec<_>>();
        for hook in hooks {
            dispatch.unhook(hook);
        }
        let report = {
            let mut state = self.state.lock().unwrap();
            if state.scanning {
                state.scanning = false;
                None
            } else {
                let contract = if state.gacha && toolbox_plugin::settings::truthy(&state.contract) {
                    Some(state.contract.clone())
                } else {
                    None
                };
                if state.use_delay && state.opened == 0 {
                    state.opened = state.used;
                }
                if !state.gacha {
                    state.opened += 1;
                }
                if let Some(timer) = state.timer {
                    self.runtime.clone().cancel_timer(timer);
                }
                let elapsed = (self.clock)().saturating_sub(state.started.unwrap_or(0));
                let opened = state.opened;
                state.enabled = false;
                state.gacha = false;
                state.contract = json!(0);
                state.box_event = None;
                state.opened = 0;
                state.used = 0;
                Some((contract, elapsed, opened))
            }
        };
        if let Some((contract, elapsed, opened)) = report {
            if let Some(contract) = contract {
                packet::send(dispatch, "C_GACHA_CANCEL", 1, json!({"id":contract}))?;
            }
            let seconds = elapsed / 1000;
            let per_box = elapsed as f64 / opened as f64 / 1000.0;
            self.message(dispatch,&format!("Box opener stopped. Opened: {opened} boxes. Time elapsed: {:02}:{:02}:{:02}. Per box: {} sec",seconds/3600%24,seconds/60%60,seconds%60,precision2(per_box)))?;
        } else {
            self.message(dispatch, "Scanning for a box is aborted")?;
        }
        Ok(())
    }
}
fn precision2(value: f64) -> String {
    if !value.is_finite() {
        return toolbox_plugin::js_number::display(value);
    }
    if value == 0.0 {
        return "0.0".into();
    }
    let exponent = value.abs().log10().floor() as i32;
    if !(-6..2).contains(&exponent) {
        let text = format!("{value:.1e}");
        let parts: Vec<_> = text.split('e').collect();
        let exponent = parts[1].parse::<i32>().unwrap_or(0);
        format!(
            "{}e{}{exponent}",
            parts[0],
            if exponent >= 0 { "+" } else { "" }
        )
    } else {
        format!("{:.*}", (1 - exponent).max(0) as usize, value)
    }
}
toolbox_plugin::export!("generic-box-opener-item-user", toolbox_plugin_generic_box_opener_item_user, install);
