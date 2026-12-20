use crate::{
    chat::Chat,
    game_model::Model,
    packet,
    ports::{Port, Services},
    runtime::{Owner, Runtime},
};
use anyhow::{ensure, Context, Result};
use serde_json::{json, Value};
use std::{
    collections::{HashMap, VecDeque},
    sync::{Arc, Mutex, Weak},
};
use toolbox_core::{
    compile_def_str, CompiledDefinition, Dispatch, HookFilter, HookOptions, ParsedHookOutcome,
    RawHookOutcome,
};

const SLOT: &str = "CU_ASURA_CARD_FUSION_SLOT";
const START: &str = "CU_ASURA_CARD_FUSION_START";
const ACK: &str = "SU_ASURA_CARD_FUSION_SLOT_ACK";
const RESULT: &str = "SU_ASURA_CARD_FUSION_RESULT";
const STATE: &str = "SU_ASURA_CARD_FUSION_STATE";
const UPDATE: &str = "SU_ASURA_CARD_FUSION_UPDATE";
const LIMIT: u64 = 20;
const GRADES: [&str; 3] = ["common", "uncommon", "rare"];
const EXCLUDED: [u64; 6] = [341034, 340034, 311068, 310068, 311027, 310027];
macro_rules! schema {
    ($name:literal) => {
        include_str!(concat!("../assets/card-fusion/376012/", $name, ".1.def"))
    };
}
const COLLECTION: &[(&str, u16, &str)] = &[
    ("S_CARD_DATA", 20604, schema!("S_CARD_DATA")),
    ("S_REGISTER_CARD", 38933, schema!("S_REGISTER_CARD")),
];
const CUSTOM: &[(&str, u16, &str)] = &[
    (SLOT, 61943, schema!("CU_ASURA_CARD_FUSION_SLOT")),
    (START, 61944, schema!("CU_ASURA_CARD_FUSION_START")),
    (RESULT, 61947, schema!("SU_ASURA_CARD_FUSION_RESULT")),
    (STATE, 61948, schema!("SU_ASURA_CARD_FUSION_STATE")),
    (ACK, 62000, schema!("SU_ASURA_CARD_FUSION_SLOT_ACK")),
    (UPDATE, 62002, schema!("SU_ASURA_CARD_FUSION_UPDATE")),
];

fn bind(d: &mut Dispatch, specs: &[(&str, u16, &str)], builtin: bool) -> Result<()> {
    for &(name, code, source) in specs {
        let pair = (d.opcode_for_name(name), d.name_for_opcode(code));
        ensure!(
            pair == (Some(code), Some(name)) || (!builtin && pair == (None, None)),
            "Incompatible binding for {name}"
        );
        ensure!(!d.has_packet_padding(name), "Unexpected padding for {name}");
        let expected = compile_def_str(source, false)?;
        if d.definition_source(name, 1).is_ok() {
            let (_, actual) = d.get_compiled_definition(name, Some(1))?;
            ensure!(
                matches!((&expected,actual.as_ref()),(CompiledDefinition::Standard{fields:a,has_padding:false,..},CompiledDefinition::Standard{fields:b,has_padding:false,..}) if a==b)
                    && d.definition_readable(name, 1)?
                    && d.definition_writeable(name, 1)?,
                "Incompatible schema for {name}"
            );
        }
    }
    for &(name, code, source) in specs {
        if d.opcode_for_name(name).is_none() {
            d.add_opcode(name, code);
        }
        d.add_definition(name, 1, source, false)?;
    }
    Ok(())
}
fn require(d: &mut Dispatch, name: &str, v: u32, write: bool) -> Result<()> {
    ensure!(
        d.opcode_for_name(name).is_some()
            && d.definition_readable(name, v)?
            && (!write || d.definition_writeable(name, v)?),
        "Missing required {name}.{v}"
    );
    d.get_compiled_definition(name, Some(v))?;
    Ok(())
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Open,
    Clear,
    Add(usize),
    Result,
    Closing,
    Restart,
}
#[derive(Clone, Copy, Debug)]
struct Stack {
    id: u64,
    dbid: u64,
    amount: u64,
    grade: Option<u8>,
}
struct Run {
    grade: u8,
    phase: Phase,
    contract: Option<u32>,
    replied: bool,
    cancelled: bool,
    restart: bool,
    cards: Vec<Stack>,
    left: u64,
    before: Vec<u64>,
    revision: u64,
    reward: u64,
}
struct Registration {
    stacks: VecDeque<u64>,
    pending: Option<(u64, u64)>,
}
#[derive(Clone, Copy)]
enum Alarm {
    Registration,
    NextCard,
    Open,
    Action,
    Close,
}
struct Fusion {
    me: Arc<Model>,
    chat: Arc<Chat>,
    runtime: Runtime,
    owner: Owner,
    weak: Weak<Mutex<Self>>,
    collection: Option<HashMap<u64, u64>>,
    register: Option<Registration>,
    run: Option<Run>,
    registration_error: Option<String>,
    fusion_error: Option<String>,
    manual: Option<u32>,
    timer: Option<u64>,
    request: u32,
    revision: u64,
}
#[cfg(feature = "memory-profile")]
impl crate::memory_profile::Source for Mutex<Fusion> {
    fn memory_stats(&self) -> serde_json::Value {
        use crate::memory_profile::{hash_storage, ByteEstimate};
        use std::mem::size_of;
        let state = self.lock().unwrap();
        let mut bytes = 16 + size_of::<Self>();
        if let Some(collection) = &state.collection {
            bytes += hash_storage::<u64, u64>(collection.capacity());
        }
        if let Some(run) = &state.run {
            bytes += run.cards.capacity() * size_of::<Stack>();
            bytes += run.before.capacity() * size_of::<u64>();
        }
        if let Some(registration) = &state.register {
            bytes += registration.stacks.capacity() * size_of::<u64>();
        }
        bytes += state.registration_error.as_ref().map_or(0, String::capacity);
        bytes += state.fusion_error.as_ref().map_or(0, String::capacity);
        serde_json::json!({"kind":"card_fusion","collection_items":state.collection.as_ref().map_or(0, HashMap::len),
            "fusion_active":state.run.is_some(),"registration_active":state.register.is_some(),
            "estimated_heap":ByteEstimate::exact(bytes).json()})
    }
}
impl Fusion {
    fn say(&self, d: &mut Dispatch, msg: &str) -> Result<()> {
        self.chat.message(d, Some("Card Fusion"), msg)
    }
    fn cancel(&mut self) {
        if let Some(id) = self.timer.take() {
            self.runtime.cancel_timer(id);
        }
    }
    fn alarm(&mut self, delay: u64, kind: Alarm) -> Result<()> {
        self.cancel();
        let weak = self.weak.clone();
        self.timer=Some(self.runtime.timer(&self.owner,delay,None,move|_,d,_|{
            let Some(shared)=weak.upgrade()else{return Ok(())};let mut s=shared.lock().unwrap();s.timer=None;
            match kind {
                Alarm::NextCard=>s.next_card(d),
                Alarm::Registration=>{s.register=None;s.say(d,"Registration timed out. Check your collection before trying again.")},
                Alarm::Open=>s.stop(d,"The server did not grant the fusion contract."),
                Alarm::Action=>s.stop(d,"The server did not confirm the fusion action. Check your inventory before restarting."),
                Alarm::Close=>{if let Some(r)=s.run.as_mut(){r.restart=false;}s.say(d,"Closure was not confirmed. Re-enter your character.")},
            }
        })?);
        Ok(())
    }
    fn stacks(&self) -> Vec<Stack> {
        self.me
            .inventory
            .bag_or_pocket_items()
            .into_iter()
            .filter_map(|item| {
                let i = item.lock().unwrap();
                let amount = i.fields["amount"].as_u64()?;
                let data = i.data.as_ref()?.lock().unwrap();
                if amount == 0 || data.get("combatItemType")?.as_str()? != "COLLECTION_CARD" {
                    return None;
                }
                let grade = data.get("rareGrade").and_then(|v| {
                    v.as_u64()
                        .and_then(|n| n.try_into().ok())
                        .or_else(|| v.as_str()?.parse().ok())
                });
                Some(Stack {
                    id: i.fields["id"].as_u64()?,
                    dbid: i.fields["dbid"].as_u64()?,
                    amount,
                    grade,
                })
            })
            .collect()
    }
    fn inventory_problem(&self) -> Option<&'static str> {
        if self.collection.is_none() {
            return Some("Waiting for card collection data.");
        }
        match self.me.inventory.free_inventory_slots() {
            None => Some("Waiting for inventory data."),
            Some(0..=3) => Some("Four free inventory slots are required."),
            _ => None,
        }
    }
    fn eligible(&self, s: &Stack, grade: u8) -> bool {
        s.grade == Some(grade)
            && !EXCLUDED.contains(&s.id)
            && self
                .collection
                .as_ref()
                .and_then(|c| c.get(&s.id))
                .copied()
                .unwrap_or(0)
                >= LIMIT
    }
    fn select(&self, grade: u8) -> Vec<Stack> {
        let mut stacks = self.stacks();
        stacks.retain(|s| self.eligible(s, grade));
        stacks.sort_by_key(|s| std::cmp::Reverse(s.amount));
        let mut selected = Vec::new();
        for s in stacks {
            if !selected.iter().any(|x: &Stack| x.id == s.id) {
                selected.push(s);
            }
            if selected.len() == 4 {
                break;
            }
        }
        selected
    }
    fn game_id(&self) -> u64 {
        self.me.me.snapshot()["gameId"].as_u64().unwrap_or(0)
    }
    fn next_card(&mut self, d: &mut Dispatch) -> Result<()> {
        let bag = self.stacks();
        while let Some(dbid) = self.register.as_mut().and_then(|r| r.stacks.pop_front()) {
            let Some(item) = bag.iter().find(|s| s.dbid == dbid) else {
                continue;
            };
            let owned = self
                .collection
                .as_ref()
                .and_then(|c| c.get(&item.id))
                .copied()
                .unwrap_or(0);
            let amount = LIMIT.saturating_sub(owned).min(item.amount);
            if amount == 0 {
                continue;
            }
            self.register.as_mut().unwrap().pending = Some((item.id, owned + amount));
            self.alarm(4000, Alarm::Registration)?;
            let sent = packet::send(
                d,
                "C_USE_ITEM",
                3,
                json!({"gameId":self.game_id(),"id":item.id,"dbid":dbid,"target":0,"amount":amount,"loc":{"x":0,"y":0,"z":0},"dest":{"x":0,"y":0,"z":0},"w":0,"unk4":false}),
            );
            if !matches!(sent, Ok(true)) {
                self.cancel();
                self.register = None;
                self.say(
                    d,
                    "Could not send the card registration request. Registration stopped.",
                )?;
            }
            return Ok(());
        }
        self.register = None;
        self.say(d, "Card registration complete.")
    }
    fn open(&mut self, d: &mut Dispatch) -> Result<()> {
        let r = self.run.as_mut().unwrap();
        r.phase = Phase::Open;
        r.replied = false;
        r.contract = None;
        self.alarm(4000, Alarm::Open)?;
        if !matches!(
            packet::send(
                d,
                "C_REQUEST_CONTRACT",
                1,
                json!({"type":103,"unk4":3,"name":"","data":[]})
            ),
            Ok(true)
        ) {
            self.cancel();
            self.run = None;
            self.say(d, "Could not request the fusion contract.")?;
        }
        Ok(())
    }
    fn close(&mut self, d: &mut Dispatch, restart: bool) -> Result<()> {
        self.cancel();
        let r = self.run.as_mut().unwrap();
        r.phase = Phase::Closing;
        r.restart = restart;
        if !matches!(
            packet::send(
                d,
                "C_CANCEL_CONTRACT",
                1,
                json!({"type":103,"id":r.contract.unwrap() as i32})
            ),
            Ok(true)
        ) {
            r.restart = false;
            return self.say(d, "Could not close fusion. Re-enter your character.");
        }
        self.alarm(4000, Alarm::Close)
    }
    fn stop(&mut self, d: &mut Dispatch, reason: &str) -> Result<()> {
        let Some(r) = self.run.as_mut() else {
            return Ok(());
        };
        if r.cancelled || (r.phase == Phase::Closing && !r.restart) {
            return Ok(());
        }
        r.restart = false;
        let phase = r.phase;
        self.say(d, &format!("Fusion ended. {reason}"))?;
        match phase {
            Phase::Closing => Ok(()),
            Phase::Restart => {
                self.cancel();
                self.run = None;
                Ok(())
            }
            Phase::Open => {
                self.cancel();
                self.run.as_mut().unwrap().cancelled = true;
                Ok(())
            }
            _ => self.close(d, false),
        }
    }
    fn action(&mut self, d: &mut Dispatch, phase: Phase) -> Result<()> {
        let bag = self.stacks();
        let r = self.run.as_ref().unwrap();
        if phase != Phase::Clear {
            if let Some(problem) = self.inventory_problem() {
                return self.stop(d, problem);
            }
            if !r.cards.iter().all(|selected| {
                selected.amount > 0
                    && bag.iter().any(|s| {
                        s.dbid == selected.dbid && s.id == selected.id && self.eligible(s, r.grade)
                    })
            }) {
                return self.stop(d, "Selected stacks changed during placement.");
            }
        }
        let r = self.run.as_mut().unwrap();
        r.phase = phase;
        self.request = self.request.wrapping_add(1);
        let mut event =
            json!({"mode":3,"tab":0,"contractId":r.contract.unwrap(),"requestId":self.request});
        let name = match phase {
            Phase::Clear => {
                event["operation"] = json!(1);
                SLOT
            }
            Phase::Add(i) => {
                let card = r.cards[i];
                event["operation"] = json!(2);
                event["slot"] = json!(i);
                event["cardId"] = json!(card.id);
                event["amount"] = json!(1);
                event["dbid"] = json!(card.dbid);
                SLOT
            }
            Phase::Result => {
                r.revision = self.revision;
                r.before = r
                    .cards
                    .iter()
                    .map(|card| bag.iter().find(|s| s.dbid == card.dbid).unwrap().amount)
                    .collect();
                event["option"] = json!(5);
                START
            }
            _ => unreachable!(),
        };
        self.alarm(4000, Alarm::Action)?;
        // Asura's client opcodes start with CU_, outside packet::send's C_ convention.
        let sent = packet::event(d, name, 1, &event)
            .and_then(|fields| d.write_message(true, name, Some(1), &fields));
        if !matches!(sent, Ok(true)) {
            self.stop(d, &format!("Could not send {name}."))?;
        }
        Ok(())
    }
    fn restart_ready(&mut self, d: &mut Dispatch) -> Result<()> {
        let Some(r) = self.run.as_ref() else {
            return Ok(());
        };
        if r.phase != Phase::Restart || self.revision <= r.revision {
            return Ok(());
        }
        if !r.cards.iter().zip(&r.before).all(|(card, before)| {
            card.id == r.reward
                || self
                    .me
                    .inventory
                    .item_by_dbid(card.dbid)
                    .and_then(|item| item.lock().unwrap().fields["amount"].as_u64())
                    .unwrap_or(0)
                    < *before
        }) {
            return Ok(());
        }
        if let Some(problem) = self.inventory_problem() {
            return self.stop(d, problem);
        }
        if self.select(r.grade).len() < 4 {
            return self.stop(d, "Fewer than four eligible card types remain.");
        }
        self.open(d)
    }
    fn custom(&mut self, d: &mut Dispatch, name: &str, e: &Value) -> Result<bool> {
        let Some(r) = self.run.as_ref() else {
            return Ok(false);
        };
        if r.contract.map(u64::from) != e["contractId"].as_u64() {
            return Ok(false);
        }
        let mode = e["mode"] == 3 && e["tab"] == 0;
        let phase = r.phase;
        if name == STATE && !mode && phase != Phase::Closing {
            self.stop(d, "The server changed the fusion mode or tab.")?;
        } else if mode && e["requestId"] == self.request {
            match (name, phase) {
                (ACK, Phase::Clear | Phase::Add(_)) => {
                    let (op, id, amount, dbid) = match phase {
                        Phase::Add(i) => {
                            let s = r.cards[i];
                            (2, s.id, 1, s.dbid)
                        }
                        _ => (1, 0, 0, 0),
                    };
                    if e["operation"] != op
                        || e["cardId"] != id
                        || e["amount"] != amount
                        || e["dbid"] != dbid
                    {
                        self.stop(d, "Slot confirmation did not match the request.")?;
                    } else if phase == Phase::Clear {
                        if let Some(problem) = self.inventory_problem() {
                            self.stop(d, problem)?;
                        } else {
                            let cards = self.select(r.grade);
                            if cards.len() < 4 {
                                self.stop(d, "Fewer than four eligible card types remain.")?;
                            } else {
                                let r = self.run.as_mut().unwrap();
                                r.left = cards.iter().map(|s| s.amount).min().unwrap();
                                r.cards = cards;
                                self.action(d, Phase::Add(0))?;
                            }
                        }
                    } else if let Phase::Add(i) = phase {
                        if i < 3 {
                            self.action(d, Phase::Add(i + 1))?;
                        } else {
                            let r = self.run.as_mut().unwrap();
                            r.left = r.left.min(e["remaining"].as_u64().unwrap_or(0));
                            if r.left == 0 {
                                self.stop(d, "No fusions available.")?;
                            } else {
                                self.action(d, Phase::Result)?;
                            }
                        }
                    }
                }
                (RESULT, Phase::Result) if e["option"] == 5 => {
                    let reward = e["rewardCardId"].as_u64().unwrap_or(0);
                    if reward == 0 || e["rewardAmount"].as_u64().unwrap_or(0) == 0 {
                        self.stop(d, "No confirmed fusion reward.")?;
                    } else {
                        let r = self.run.as_mut().unwrap();
                        for s in &mut r.cards {
                            s.amount -= 1;
                        }
                        r.left = (r.left - 1).min(e["remaining"].as_u64().unwrap_or(0));
                        if r.left > 0 {
                            self.action(d, Phase::Result)?;
                        } else {
                            r.reward = reward;
                            self.close(d, true)?;
                        }
                    }
                }
                _ => {}
            }
        }
        Ok(true)
    }
    fn observe(&mut self, d: &mut Dispatch, name: &str, e: &Value) -> Result<bool> {
        let contract = e["id"].as_i64().unwrap_or(0) as u32;
        match name {
            "S_CARD_DATA" if e["gameId"] == self.game_id() => {
                self.collection = Some(
                    e["cards"]
                        .as_array()
                        .context("Missing collection")?
                        .iter()
                        .filter_map(|row| {
                            Some((row["cardId"].as_u64()?, row["cardCount"].as_u64()?))
                        })
                        .collect(),
                );
            }
            "S_REGISTER_CARD" => {
                if let (Some(collection), Some(id), Some(count)) = (
                    &mut self.collection,
                    e["cardId"].as_u64(),
                    e["count"].as_u64(),
                ) {
                    collection.insert(id, count);
                    if let Some(reg) = &mut self.register {
                        if let Some((pending, expected)) = reg.pending {
                            if id == pending {
                                reg.pending = None;
                                self.cancel();
                                if expected != count {
                                    self.register = None;
                                    self.say(
                                        d,
                                        "Registered count did not match. Registration stopped.",
                                    )?;
                                } else {
                                    self.alarm(100, Alarm::NextCard)?;
                                }
                            }
                        }
                    }
                }
            }
            "C_USE_ITEM"
                if self.register.is_some() && self.stacks().iter().any(|s| e["id"] == s.id) =>
            {
                self.register = None;
                self.cancel();
                self.say(d, "Manual card use detected. Registration stopped.")?;
            }
            SLOT | START => {
                if self.run.as_ref().and_then(|r| r.contract).map(u64::from)
                    == e["contractId"].as_u64()
                {
                    self.stop(d, "Manual fusion input detected.")?;
                }
            }
            _ if e["type"] != 103 => {}
            "C_REQUEST_CONTRACT" => {
                if self.run.as_ref().is_some_and(|r| r.phase == Phase::Open) {
                    self.cancel();
                    self.run = None;
                    self.say(d, "Random Fusion was opened manually.")?;
                } else {
                    self.stop(d, "Random Fusion was opened manually.")?;
                }
            }
            "S_REPLY_REQUEST_CONTRACT" => {
                if let Some(r) = &mut self.run {
                    if r.phase == Phase::Open {
                        r.replied = true;
                        return Ok(true);
                    }
                }
            }
            "S_REQUEST_CONTRACT" => {
                if let Some(r) = &mut self.run {
                    if r.contract == Some(contract) {
                        return Ok(true);
                    }
                    if r.phase == Phase::Open
                        && r.replied
                        && contract != 0
                        && e["senderId"] == self.me.me.snapshot()["gameId"]
                        && e["recipientId"] == 0
                    {
                        r.contract = Some(contract);
                        if r.cancelled {
                            self.close(d, false)?;
                        } else {
                            self.action(d, Phase::Clear)?;
                        }
                        return Ok(true);
                    }
                }
                self.manual = Some(contract);
                if self.run.as_ref().is_some_and(|r| r.phase == Phase::Open) {
                    self.cancel();
                    self.run = None;
                    self.say(d, "Another Random Fusion window opened.")?;
                } else {
                    self.stop(d, "Another Random Fusion window opened.")?;
                }
            }
            "S_CANCEL_CONTRACT" | "S_REJECT_CONTRACT" => {
                let rejected = name == "S_REJECT_CONTRACT";
                if !rejected && self.manual == Some(contract) {
                    self.manual = None;
                }
                if let Some(r) = &mut self.run {
                    if rejected && r.phase == Phase::Open {
                        self.cancel();
                        self.run = None;
                        self.say(d, "The server rejected opening Random Fusion.")?;
                        return Ok(true);
                    }
                    if r.contract != Some(contract) {
                        return Ok(false);
                    }
                    if !rejected && r.phase == Phase::Closing && r.restart {
                        r.contract = None;
                        r.phase = Phase::Restart;
                        r.restart = false;
                        self.cancel();
                        self.restart_ready(d)?;
                    } else if rejected {
                        self.stop(d, "The server rejected the contract action.")?;
                    } else {
                        self.cancel();
                        self.run = None;
                    }
                    return Ok(true);
                }
            }
            "C_CANCEL_CONTRACT" => {
                if let Some(r) = &mut self.run {
                    if r.contract == Some(contract) {
                        r.phase = Phase::Closing;
                        r.restart = false;
                        self.alarm(4000, Alarm::Close)?;
                        self.say(d, "Random Fusion was closed manually.")?;
                    }
                }
            }
            _ => {}
        }
        Ok(false)
    }
    fn command(&mut self, d: &mut Dispatch, name: &str, args: &[String]) -> Result<()> {
        if name == "fusestop" || (name == "cardfusion" && args.first().is_some_and(|a| a == "stop"))
        {
            if name == "cardfusion" && self.register.take().is_some() {
                self.cancel();
                return self.say(d, "Card registration stopped.");
            }
            return self.stop(d, "Stopped by command.");
        }
        if name == "cardfusion" {
            if args.first().map(String::as_str) != Some("register") {
                return self.say(d,"fuse 1 (common), fuse 2 (uncommon), fuse 3 (rare), fusestop, cardfusion register.");
            }
            if let Some(error) = &self.registration_error {
                return self.say(d, &format!("Registration unavailable. {error}"));
            }
            if self.run.is_some() || self.register.is_some() {
                return self.say(d, "Another card operation is already running.");
            }
            if self.collection.is_none()
                || self.game_id() == 0
                || self.me.inventory.free_inventory_slots().is_none()
            {
                return self.say(
                    d,
                    "Wait for your character, collection and inventory to load.",
                );
            }
            self.register = Some(Registration {
                stacks: self.stacks().iter().map(|s| s.dbid).collect(),
                pending: None,
            });
            return self.next_card(d);
        }
        let choice = args.first().map(String::as_str).unwrap_or("3");
        let grade = match choice {
            "1" => 0,
            "2" => 1,
            "3" => 2,
            _ => 3,
        };
        if grade > 2
            || args.len() > 2
            || args.get(1).is_some_and(|s| {
                let label = s.to_lowercase();
                label != GRADES[grade as usize] && !(grade == 1 && label == "uncommong")
            })
        {
            return self.say(
                d,
                "Use fuse 1 for common, fuse 2 for uncommon, or fuse 3 for rare.",
            );
        }
        if let Some(error) = &self.fusion_error {
            return self.say(d, &format!("Fusion unavailable. {error}"));
        }
        if self.run.is_some() || self.register.is_some() {
            return self.say(d, "Another card operation is already running.");
        }
        if self.manual.is_some() {
            return self.say(d, "Close the Random Fusion window first.");
        }
        if let Some(problem) = self.inventory_problem() {
            return self.say(d, problem);
        }
        if self.game_id() == 0 {
            return self.say(d, "Your character has not loaded yet.");
        }
        if self.select(grade).len() < 4 {
            return self.say(
                d,
                &format!(
                    "Fusion needs four eligible {} card types.",
                    GRADES[grade as usize]
                ),
            );
        }
        self.run = Some(Run {
            grade,
            phase: Phase::Open,
            contract: None,
            replied: false,
            cancelled: false,
            restart: false,
            cards: Vec::new(),
            left: 0,
            before: Vec::new(),
            revision: 0,
            reward: 0,
        });
        self.say(
            d,
            &format!("Starting fusion for {} cards.", GRADES[grade as usize]),
        )?;
        self.open(d)
    }
    fn leave(&mut self, d: &mut Dispatch) -> Result<()> {
        self.cancel();
        self.collection = None;
        self.manual = None;
        self.register = None;
        if let Some(r) = self.run.take() {
            if let Some(contract) = r.contract {
                if r.phase != Phase::Closing {
                    packet::send(
                        d,
                        "C_CANCEL_CONTRACT",
                        1,
                        json!({"type":103,"id":contract as i32}),
                    )?;
                }
            }
        }
        Ok(())
    }
}

pub(crate) fn install(
    runtime: &mut Runtime,
    owner: &Owner,
    d: &mut Dispatch,
    chat: Arc<Chat>,
    services: &Services,
) -> Result<Port> {
    let model = services
        .model
        .clone()
        .context("Card Fusion requires game state")?;
    model.initialize(d, "inventory")?;
    let collection = if d.protocol_version == 376012 {
        bind(d, COLLECTION, true)
    } else {
        Err(anyhow::anyhow!("Requires Asura protocol 376012"))
    }
    .err()
    .map(|e| e.to_string());
    let register_error = collection.clone().or_else(|| {
        require(d, "C_USE_ITEM", 3, true)
            .err()
            .map(|e| e.to_string())
    });
    let fusion_error = collection.clone().or_else(|| {
        (|| -> Result<()> {
            for name in [
                "C_REQUEST_CONTRACT",
                "S_REPLY_REQUEST_CONTRACT",
                "S_REQUEST_CONTRACT",
                "C_CANCEL_CONTRACT",
                "S_CANCEL_CONTRACT",
                "S_REJECT_CONTRACT",
            ] {
                require(d, name, 1, name.starts_with("C_"))?;
            }
            bind(d, CUSTOM, false)
        })()
        .err()
        .map(|e| e.to_string())
    });
    let seed = crate::random::range(&services.random, 1, i32::MAX as u64) as u32;
    let shared = Arc::new_cyclic(|weak| {
        Mutex::new(Fusion {
            me: model,
            chat,
            runtime: runtime.clone(),
            owner: owner.clone(),
            weak: weak.clone(),
            collection: None,
            register: None,
            run: None,
            manual: None,
            timer: None,
            request: seed,
            revision: 0,
            registration_error: register_error.clone(),
            fusion_error: fusion_error.clone(),
        })
    });
    #[cfg(feature = "memory-profile")]
    crate::memory_profile::register(&shared);
    let mut names = vec![];
    if collection.is_none() {
        names.extend([("S_CARD_DATA", 1), ("S_REGISTER_CARD", 1)]);
    }
    if register_error.is_none() {
        names.push(("C_USE_ITEM", 3));
    }
    if fusion_error.is_none() {
        names.extend(
            [
                "C_REQUEST_CONTRACT",
                "S_REPLY_REQUEST_CONTRACT",
                "S_REQUEST_CONTRACT",
                "S_CANCEL_CONTRACT",
                "S_REJECT_CONTRACT",
                "C_CANCEL_CONTRACT",
                SLOT,
                START,
            ]
            .map(|n| (n, 1)),
        );
    }
    for (name, version) in names {
        let outgoing = name.starts_with('C');
        let state = shared.clone();
        runtime.hook_parsed(
            owner,
            d,
            name,
            version,
            HookOptions {
                order: if outgoing { 100. } else { 0. },
                filter: HookFilter {
                    incoming: Some(!outgoing),
                    ..Default::default()
                },
                ..Default::default()
            },
            move |d, e, _, _| {
                let mut s = state.lock().unwrap();
                match s.observe(d, name, &Value::Object(crate::game_model::packet(e))) {
                    Ok(true) => ParsedHookOutcome::Silenced,
                    Ok(false) => ParsedHookOutcome::Pass,
                    Err(err) => {
                        s.runtime.record_error(format!("Card Fusion: {err:#}"));
                        ParsedHookOutcome::Pass
                    }
                }
            },
        )?;
    }
    if fusion_error.is_none() {
        for (name, len) in [(ACK, 40), (RESULT, 32), (STATE, 40), (UPDATE, 24)] {
            let state = shared.clone();
            runtime.hook_raw(
                owner,
                d,
                name,
                HookOptions {
                    filter: HookFilter {
                        incoming: Some(true),
                        ..Default::default()
                    },
                    ..Default::default()
                },
                move |d, _, bytes, _, _, _| {
                    if bytes.len() != len
                        || usize::from(u16::from_le_bytes([bytes[0], bytes[1]])) != len
                    {
                        return RawHookOutcome::Pass;
                    }
                    let mut s = state.lock().unwrap();
                    let result = d.parse_packet(name, Some(1), bytes).and_then(|fields| {
                        s.custom(d, name, &Value::Object(crate::game_model::packet(&fields)))
                    });
                    match result {
                        Ok(true) => RawHookOutcome::Silenced,
                        Ok(false) => RawHookOutcome::Pass,
                        Err(e) => {
                            s.runtime.record_error(format!("Card Fusion: {e:#}"));
                            RawHookOutcome::Pass
                        }
                    }
                },
            )?;
        }
    }
    for name in ["fuse", "fusestop", "cardfusion"] {
        let state = shared.clone();
        runtime.register_command(owner, &[name], move |_, d, args| {
            state.lock().unwrap().command(d, name, args)?;
            Ok(Value::Null)
        })?;
    }
    let state = shared.clone();
    runtime.on(owner, "game.inventory.update", false, move |_, d, _| {
        let mut s = state.lock().unwrap();
        s.revision = s.revision.wrapping_add(1);
        s.restart_ready(d)
    })?;
    for signal in ["game.leave_game", "toolbox.before_unload.card-fusion"] {
        let state = shared.clone();
        runtime.on(owner, signal, false, move |_, d, _| {
            state.lock().unwrap().leave(d)
        })?;
    }
    Ok(Port {
        owner: owner.clone(),
        settings: None,
        save: false,
        cleanup: None,
        poll: None,
        save_state: None,
        restore_state: None,
    })
}
