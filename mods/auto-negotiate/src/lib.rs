//! Auto Negotiate: accepts or declines broker offers for you.
use anyhow::Result;
use serde_json::{json, Value};
use std::{
    collections::{HashMap, VecDeque},
    path::Path,
    sync::{Arc, Mutex},
};
use toolbox_plugin::{
    chat::Chat,
    packet,
    ports::{Millis, Port, Services},
    random::{range, Random},
    runtime::{Owner, Runtime},
    Dispatch, HookFilter, HookOptions, ParsedHookOutcome,
};

const ID: &str = "auto-negotiate";

struct Recent {
    deal: Value,
    timer: u64,
}
struct State {
    recent: HashMap<String, Recent>,
    pending: VecDeque<Value>,
    current: Option<Value>,
    contract: Option<Value>,
    action: Option<u64>,
    cancel: Option<u64>,
    last: Option<Value>,
}
struct Negotiator {
    state: Mutex<State>,
    runtime: Runtime,
    owner: Owner,
    chat: Arc<Chat>,
    prefix: String,
    random: Random,
}
fn kind(packet: &Value) -> bool {
    packet["type"] == 35 || packet["type"] == 36
}
fn key(packet: &Value) -> String {
    format!("{}-{}", packet["playerId"], packet["listing"])
}
fn same(a: &Value, b: &Value) -> bool {
    a["playerId"] == b["playerId"] && a["listing"] == b["listing"]
}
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
    let source = Arc::new(Negotiator {
        state: Mutex::new(State {
            recent: HashMap::new(),
            pending: VecDeque::new(),
            current: None,
            contract: None,
            action: None,
            cancel: None,
            last: None,
        }),
        runtime: runtime.clone(),
        owner: owner.clone(),
        chat,
        prefix,
        random: services.random.clone(),
    });
    let engine = source.clone();
    runtime.register_command(owner, &["nretry"], move |_, dispatch, _| {
        let last = engine.state.lock().unwrap().last.clone();
        if let Some(last) = last {
            engine.message(dispatch, "Retrying last deal suggestion...")?;
            packet::send(dispatch, "S_TRADE_BROKER_DEAL_SUGGESTED", 1, last)?;
        } else {
            engine.message(dispatch, "No deal to retry")?;
        }
        Ok(Value::Null)
    })?;
    let engine = source.clone();
    runtime.hook_parsed(
        owner,
        dispatch,
        "S_TRADE_BROKER_DEAL_SUGGESTED",
        1,
        HookOptions {
            order: 100.0,
            filter: HookFilter {
                fake: None,
                ..Default::default()
            },
            once: false,
        },
        move |_, fields, _, _| {
            let value = Value::Object(toolbox_plugin::game_model::packet(fields));
            {
                let mut state = engine.state.lock().unwrap();
                state.last = Some(value.clone());
                state.pending.retain(|pending| !same(pending, &value));
            }
            if engine.compare(&value) != 0 {
                engine.state.lock().unwrap().pending.push_back(value);
                let _ = engine.queue(true);
                ParsedHookOutcome::Silenced
            } else {
                let key = key(&value);
                if let Some(previous) = engine.state.lock().unwrap().recent.remove(&key) {
                    engine.runtime.clone().cancel_timer(previous.timer);
                }
                let weak = Arc::downgrade(&engine);
                let remove = key.clone();
                let timer = engine.runtime.clone().timer(
                    &engine.owner,
                    range(&engine.random, 22313, 31324),
                    None,
                    move |_, _, _| {
                        if let Some(engine) = weak.upgrade() {
                            engine.state.lock().unwrap().recent.remove(&remove);
                        }
                        Ok(())
                    },
                );
                if let Ok(timer) = timer {
                    engine
                        .state
                        .lock()
                        .unwrap()
                        .recent
                        .insert(key, Recent { deal: value, timer });
                }
                ParsedHookOutcome::Pass
            }
        },
    )?;
    let engine = source.clone();
    runtime.hook_parsed(
        owner,
        dispatch,
        "S_TRADE_BROKER_REQUEST_DEAL_RESULT",
        1,
        HookOptions::default(),
        move |dispatch, fields, _, _| {
            let current = engine.state.lock().unwrap().current.is_some();
            if current {
                if fields.get("ok").map(toolbox_plugin::game_model::value) != Some(json!(true)) {
                    let _ = engine.end(dispatch);
                }
                ParsedHookOutcome::Silenced
            } else {
                ParsedHookOutcome::Pass
            }
        },
    )?;
    let engine = source.clone();
    runtime.hook_parsed(
        owner,
        dispatch,
        "S_TRADE_BROKER_DEAL_INFO_UPDATE",
        1,
        HookOptions::default(),
        move |_, fields, _, _| {
            let value = Value::Object(toolbox_plugin::game_model::packet(fields));
            let current = engine.state.lock().unwrap().current.clone();
            let Some(current) = current else {
                return ParsedHookOutcome::Pass;
            };
            let seller = value["sellerStage"].as_u64().unwrap_or(0);
            if value["buyerStage"] == 2 && seller < 2 {
                let delay = if seller == 0 {
                    range(&engine.random, 717, 1348)
                } else {
                    1
                };
                let weak = Arc::downgrade(&engine);
                let _ = engine.runtime.clone().timer(
                    &engine.owner,
                    delay,
                    None,
                    move |_, dispatch, _| {
                        if let Some(engine) = weak.upgrade() {
                            let active = engine.state.lock().unwrap().current.clone();
                            if let Some(active) = active.filter(|active| {
                                same(active, &current)
                                    && value["price"].as_u64().unwrap_or(0)
                                        >= active["offeredPrice"].as_u64().unwrap_or(0)
                            }) {
                                packet::send(
                                    dispatch,
                                    "C_TRADE_BROKER_DEAL_CONFIRM",
                                    1,
                                    json!({"listing":active["listing"],"stage":seller+1}),
                                )?;
                            } else {
                                engine.end(dispatch)?;
                            }
                        }
                        Ok(())
                    },
                );
            }
            ParsedHookOutcome::Silenced
        },
    )?;
    let engine = source.clone();
    runtime.hook_parsed(
        owner,
        dispatch,
        "S_REQUEST_CONTRACT",
        1,
        HookOptions::default(),
        move |_, fields, _, _| {
            let value = Value::Object(toolbox_plugin::game_model::packet(fields));
            let current = engine.state.lock().unwrap().current.is_some();
            if current && kind(&value) {
                engine.state.lock().unwrap().contract = Some(value);
                let _ = engine.end_timeout();
                ParsedHookOutcome::Silenced
            } else {
                ParsedHookOutcome::Pass
            }
        },
    )?;
    for name in ["S_REPLY_REQUEST_CONTRACT", "S_ACCEPT_CONTRACT"] {
        let engine = source.clone();
        runtime.hook_parsed(
            owner,
            dispatch,
            name,
            1,
            HookOptions::default(),
            move |_, fields, _, _| {
                let pending = fields.get("type").map(toolbox_plugin::game_model::value) == Some(json!(35));
                if engine.state.lock().unwrap().current.is_some() && pending {
                    let _ = engine.end_timeout();
                    ParsedHookOutcome::Silenced
                } else {
                    ParsedHookOutcome::Pass
                }
            },
        )?;
    }
    for name in ["S_REJECT_CONTRACT", "S_CANCEL_CONTRACT"] {
        let engine = source.clone();
        runtime.hook_parsed(owner,dispatch,name,1,HookOptions::default(),move|dispatch,fields,_,_|{let value=Value::Object(toolbox_plugin::game_model::packet(fields));let current=engine.state.lock().unwrap().current.clone();if let Some(current)=current.filter(|_|kind(&value)){if name=="S_REJECT_CONTRACT"{let _=engine.message(dispatch,&format!("{} aborted negotiation.",current["name"].as_str().unwrap_or("undefined")));if value["type"]==35{let _=packet::send(dispatch,"C_TRADE_BROKER_REJECT_SUGGEST",1,json!({"playerId":current["playerId"],"listing":current["listing"]}));}}engine.state.lock().unwrap().contract=None;let _=engine.end(dispatch);ParsedHookOutcome::Silenced}else{ParsedHookOutcome::Pass}})?;
    }
    let engine = source.clone();
    runtime.hook_parsed(
        owner,
        dispatch,
        "S_SYSTEM_MESSAGE",
        1,
        HookOptions::default(),
        move |dispatch, fields, _, _| {
            let current = engine.state.lock().unwrap().current.clone();
            if let Some(current) = current {
                if let Some(message) = fields
                    .get("message")
                    .map(toolbox_plugin::game_model::value)
                    .and_then(|value| value.as_str().map(str::to_owned))
                {
                    if let Ok(message) = dispatch.parse_system_message(&message) {
                        if message.id == "SMT_MEDIATE_TRADE_CANCEL_OPPONENT" {
                            let _ = engine.message(
                                dispatch,
                                &format!(
                                    "{} cancelled negotiation.",
                                    current["name"].as_str().unwrap_or("undefined")
                                ),
                            );
                            return ParsedHookOutcome::Silenced;
                        }
                        if message.id == "SMT_MEDIATE_SUCCESS_SELL" {
                            let _ = engine.message(dispatch, "Deal successful");
                        }
                    }
                }
            }
            ParsedHookOutcome::Pass
        },
    )?;
    let engine = source.clone();
    runtime.hook_parsed(
        owner,
        dispatch,
        "C_REQUEST_CONTRACT",
        1,
        HookOptions::default(),
        move |dispatch, fields, _, _| {
            let value = Value::Object(toolbox_plugin::game_model::packet(fields));
            if value["type"] == 35 {
                if let Some(bytes) = value["data"]["data"]
                    .as_array()
                    .filter(|bytes| bytes.len() >= 8)
                {
                    let word = |offset: usize| {
                        u32::from_le_bytes(std::array::from_fn(|index| {
                            bytes[offset + index].as_u64().unwrap_or(0) as u8
                        }))
                    };
                    let key = format!("{}-{}", word(0), word(4));
                    let deal = engine
                        .state
                        .lock()
                        .unwrap()
                        .recent
                        .get(&key)
                        .map(|recent| recent.deal.clone());
                    if let Some(deal) = deal {
                        engine.state.lock().unwrap().current = Some(deal.clone());
                        let _ = engine.message(
                            dispatch,
                            &format!(
                                "Handling negotiation with {}...",
                                deal["name"].as_str().unwrap_or("undefined")
                            ),
                        );
                        let kind = value["type"].clone();
                        let _ = engine.runtime.clone().timer(
                            &engine.owner,
                            0,
                            None,
                            move |_, dispatch, _| {
                                packet::send(
                                    dispatch,
                                    "S_REPLY_REQUEST_CONTRACT",
                                    1,
                                    json!({"type":kind}),
                                )?;
                                Ok(())
                            },
                        );
                    }
                }
            }
            ParsedHookOutcome::Pass
        },
    )?;
    Ok(Port {
        cleanup: Some(Arc::new(move || {
            let _ = &source;
        })),
        ..Port::new(owner)
    })
}
impl Negotiator {
    fn message(&self, dispatch: &mut Dispatch, message: &str) -> Result<()> {
        self.chat.message(dispatch, Some(&self.prefix), message)
    }
    fn compare(&self, deal: &Value) -> i32 {
        let offer = deal["offeredPrice"].as_u64().unwrap_or(0) as u128;
        let seller = deal["sellerPrice"].as_u64().unwrap_or(0) as u128;
        if 15 > range(&self.random, 0, 100) && offer < seller {
            return -1;
        }
        if 15 > range(&self.random, 0, 100) && offer > seller * 2 {
            return -1;
        }
        if offer >= seller {
            1
        } else {
            0
        }
    }
    fn queue(self: &Arc<Self>, slow: bool) -> Result<()> {
        let should = {
            let state = self.state.lock().unwrap();
            state.action.is_none() && state.current.is_none()
        };
        if should {
            let weak = Arc::downgrade(self);
            let delay = if slow {
                range(&self.random, 3643, 6712)
            } else {
                range(&self.random, 717, 1348)
            };
            let timer =
                self.runtime
                    .clone()
                    .timer(&self.owner, delay, None, move |_, dispatch, _| {
                        if let Some(engine) = weak.upgrade() {
                            engine.next(dispatch)?;
                        }
                        Ok(())
                    })?;
            self.state.lock().unwrap().action = Some(timer);
        }
        Ok(())
    }
    fn next(self: &Arc<Self>, dispatch: &mut Dispatch) -> Result<()> {
        let deal = {
            let mut state = self.state.lock().unwrap();
            state.action = None;
            state.current = state.pending.pop_front();
            state.current.clone()
        };
        let Some(deal) = deal else { return Ok(()) };
        let name = deal["name"].as_str().unwrap_or("undefined");
        if self.compare(&deal) == 1 {
            self.message(dispatch, &format!("Attempting to negotiate with {name}..."))?;
            self.message(
                dispatch,
                &format!(
                    "Price: {} - Offered: {}",
                    gold(&deal["sellerPrice"]),
                    gold(&deal["offeredPrice"])
                ),
            )?;
            let mut bytes = vec![0; 30];
            bytes[..4]
                .copy_from_slice(&(deal["playerId"].as_u64().unwrap_or(0) as u32).to_le_bytes());
            bytes[4..8]
                .copy_from_slice(&(deal["listing"].as_u64().unwrap_or(0) as u32).to_le_bytes());
            packet::send(
                dispatch,
                "C_REQUEST_CONTRACT",
                1,
                json!({"type":35,"unk2":0,"unk3":0,"unk4":0,"name":"","data":bytes}),
            )?;
        } else {
            packet::send(
                dispatch,
                "C_TRADE_BROKER_REJECT_SUGGEST",
                1,
                json!({"playerId":deal["playerId"],"listing":deal["listing"]}),
            )?;
            self.message(dispatch, &format!("Declined negotiation from {name}."))?;
            self.message(
                dispatch,
                &format!(
                    "Price: {} - Offered: {}",
                    gold(&deal["sellerPrice"]),
                    gold(&deal["offeredPrice"])
                ),
            )?;
            self.state.lock().unwrap().current = None;
            self.queue(false)?;
        }
        Ok(())
    }
    fn end_timeout(self: &Arc<Self>) -> Result<()> {
        let (old, short) = {
            let mut state = self.state.lock().unwrap();
            (state.cancel.take(), !state.pending.is_empty())
        };
        if let Some(old) = old {
            self.runtime.clone().cancel_timer(old);
        }
        let delay = if short {
            range(&self.random, 12432, 15236)
        } else {
            range(&self.random, 22313, 31324)
        };
        let weak = Arc::downgrade(self);
        let timer =
            self.runtime
                .clone()
                .timer(&self.owner, delay, None, move |_, dispatch, _| {
                    if let Some(engine) = weak.upgrade() {
                        engine.end(dispatch)?;
                    }
                    Ok(())
                })?;
        self.state.lock().unwrap().cancel = Some(timer);
        Ok(())
    }
    fn end(self: &Arc<Self>, dispatch: &mut Dispatch) -> Result<()> {
        let (old, contract) = {
            let mut state = self.state.lock().unwrap();
            (state.cancel.take(), state.contract.take())
        };
        if let Some(old) = old {
            self.runtime.clone().cancel_timer(old);
        }
        if let Some(contract) = contract {
            self.message(dispatch, "Negotiation timed out.")?;
            packet::send(
                dispatch,
                "C_CANCEL_CONTRACT",
                1,
                json!({"type":contract["type"],"id":contract["id"]}),
            )?;
            self.end_timeout()?;
            return Ok(());
        }
        self.state.lock().unwrap().current = None;
        self.queue(false)
    }
}
fn gold(value: &Value) -> String {
    let value = value.as_u64().unwrap_or(0).to_string();
    let mut out = String::new();
    if value.len() > 4 {
        let digits = &value[..value.len() - 4];
        let mut grouped = String::new();
        for (index, character) in digits.chars().enumerate() {
            if index > 0 && (digits.len() - index) % 3 == 0 {
                grouped.push(',');
            }
            grouped.push(character);
        }
        out.push_str(&format!("<font color=\"#ffb033\">{grouped}g</font>"));
    }
    if value.len() > 2 {
        out.push_str(&format!(
            "<font color=\"#d7d7d7\">{}s</font>",
            &value[value.len().saturating_sub(4)..value.len() - 2]
        ));
    }
    out.push_str(&format!(
        "<font color=\"#c87551\">{}c</font>",
        &value[value.len().saturating_sub(2)..]
    ));
    out
}
toolbox_plugin::export!("auto-negotiate", toolbox_plugin_auto_negotiate, install);
