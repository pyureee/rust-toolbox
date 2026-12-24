//! Warrior Scythe Counter, by Dominic: how many Aerial Scythes and Scythes hit during Deadly Gamble.
use crate::{
    chat::Chat,
    js_number::timeout,
    packet,
    ports::{Port, Services},
    runtime::{Owner, Runtime},
    settings::Settings,
};
use anyhow::{Context, Result};
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
};
use toolbox_core::{Dispatch, FieldValue, HookOptions, Name};

pub(crate) const ID: &str = "warrior-scythe-counter";
/// The settings a fresh install starts with. The original starts switched on.
pub(crate) const SETTINGS: &str = include_str!("../../release/modules/warrior-scythe-counter/config.json");

const DEADLY_GAMBLE: u32 = 100801;
const SCYTHES: [u32; 4] = [300900, 300930, 380100, 380130];
const AERIALS: [u32; 1] = [410131];

pub(crate) fn defaults() -> Value {
    let mut file: Value = serde_json::from_str(SETTINGS).expect("Compiled settings");
    file["data"].take()
}

#[derive(Default)]
struct Counts {
    aerial: u32,
    scythe: u32,
    /// Ends the count together with Deadly Gamble.
    timer: Option<u64>,
}
struct Counter {
    counts: Mutex<Counts>,
    settings: Arc<Settings>,
    chat: Arc<Chat>,
    prefix: String,
    owner: Owner,
}
impl Counter {
    fn start(self: &Arc<Self>, runtime: &Runtime, duration: i64) -> Result<()> {
        self.chat.log("DG START");
        let mut runtime = runtime.clone();
        let mut counts = self.counts.lock().unwrap();
        if let Some(timer) = std::mem::take(&mut *counts).timer {
            runtime.cancel_timer(timer);
        }
        let this = self.clone();
        counts.timer = Some(runtime.timer(&self.owner, timeout(duration as f64), None, move |_, dispatch, _| {
            this.end(dispatch)
        })?);
        Ok(())
    }
    fn end(&self, dispatch: &mut Dispatch) -> Result<()> {
        self.chat.log("DG END");
        let message = {
            let mut counts = self.counts.lock().unwrap();
            counts.timer = None;
            format!("AERIAL: {} / SCYTHE: {}", counts.aerial, counts.scythe)
        };
        if !self.settings.enabled("enabled") {
            return Ok(());
        }
        if self.settings.enabled("print_as_combat_message") {
            let event = json!({"type":33,"chat":false,"channel":0,"message":message});
            packet::send(dispatch, "S_DUNGEON_EVENT_MESSAGE", 2, event)?;
        }
        if self.settings.enabled("print_to_chat") {
            self.chat.message(dispatch, Some(&self.prefix), &message)?;
        }
        Ok(())
    }
    fn hit(&self, skill: u32) {
        let mut counts = self.counts.lock().unwrap();
        let name = if SCYTHES.contains(&skill) {
            counts.scythe += 1;
            "scythe"
        } else if AERIALS.contains(&skill) {
            counts.aerial += 1;
            "aerial"
        } else {
            return;
        };
        drop(counts);
        self.chat.log(&format!("{name}: {skill}"));
    }
}

fn id(event: &BTreeMap<Name, FieldValue>, key: &str) -> u64 {
    event.get(key).and_then(FieldValue::as_u64).unwrap_or(0)
}

pub(crate) fn install(
    runtime: &mut Runtime,
    owner: &Owner,
    dispatch: &mut Dispatch,
    chat: Arc<Chat>,
    services: &Services,
) -> Result<Port> {
    let model = services
        .model
        .clone()
        .context("Warrior Scythe Counter requires native game state")?;
    let settings = services.settings.get(ID)?;
    let counter = Arc::new(Counter {
        counts: Mutex::default(),
        settings: settings.clone(),
        chat,
        prefix: services.label(ID, "Scythes"),
        owner: owner.clone(),
    });
    let first = HookOptions { order: f64::NEG_INFINITY, ..Default::default() };

    let (this, me, handle) = (counter.clone(), model.me.clone(), runtime.clone());
    runtime.hook_parsed_readonly(owner, dispatch, "S_ABNORMALITY_BEGIN", 4, first, move |_, event, _, _| {
        if this.settings.enabled("enabled")
            && matches!(event.get("id"), Some(FieldValue::UInt32(DEADLY_GAMBLE)))
            && me.is(id(event, "target"))
        {
            if let Err(error) = this.start(&handle, id(event, "duration") as i64) {
                handle.record_error(format!("Warrior Scythe Counter: {error:#}"));
            }
        }
        None
    })?;

    let (this, me) = (counter.clone(), model.me.clone());
    let game_id = dispatch
        .flat_layout("S_ACTION_STAGE", Some(9))
        .ok()
        .flatten()
        .and_then(|layout| layout.field("gameId"));
    runtime.hook_lazy_readonly(owner, dispatch, "S_ACTION_STAGE", 9, first, move |dispatch, view, _, _| {
        // Most of these are other players and monsters.
        if let (Some(field), Some(reader)) = (game_id, view.flat()) {
            if !me.is(reader.read_u64(field).unwrap_or(0)) {
                return None;
            }
        }
        if this.settings.enabled("enabled") {
            if let Ok(event) = view.parsed(dispatch) {
                if let (true, Some(FieldValue::SkillId(skill))) = (me.is(id(event, "gameId")), event.get("skill")) {
                    this.hit(skill.id);
                }
            }
        }
        None
    })?;

    let bank = services.settings.clone();
    let this = counter.clone();
    runtime.register_command(owner, &["scythe"], move |_, dispatch, args| {
        let on = match args.first().map(|word| word.to_lowercase()).as_deref() {
            Some("on") => true,
            Some("off") => false,
            _ if bank.has_windows() => {
                crate::mod_windows::request(&bank, ID, 0);
                return Ok(Value::Null);
            }
            _ => !this.settings.enabled("enabled"),
        };
        this.settings.change("enabled", json!(on), true)?;
        this.chat.message(dispatch, Some(&this.prefix), if on { "enabled" } else { "disabled" })?;
        Ok(Value::Null)
    })?;
    Ok(Port {
        owner: owner.clone(),
        settings: Some(settings),
        save: false,
        cleanup: None,
        poll: None,
        save_state: None,
        restore_state: None,
    })
}
