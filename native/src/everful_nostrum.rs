//! Native port of Caali's True Everful Nostrum 2.2 (GPL-3.0). Uses the nostrum
//! and noctenium on the premium item bar again before their buffs run out.
use crate::{
    chat::Chat,
    game::{GameState, State as GameStateKind},
    game_model::{value, Model},
    js_number::{number, timeout},
    packet,
    ports::{Port, Services},
    query::{Request, Ticket},
    runtime::{Owner, Runtime},
    settings::{truthy, Settings},
};
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex,
    },
};
use toolbox_core::{CowHookOutcome, Dispatch, FieldValue, HookOptions};

const ID: &str = "true-everful-nostrum";
/// EU, NA, RU, JP, TH, TW and two regions the original does not name.
const NOSTRUM: &[i64] = &[
    152898, 184659, 201005, 201022, 855604, 201006, 201007, 201008,
];
/// Multi-Nostrum on Asura. The page picks which one is used.
const MULTI_POWER: i64 = 89067;
const MULTI_CRIT: i64 = 207546;
/// JP.
const NOCTENIUM: &[i64] = &[100451];
const NOSTRUM_BUFFS: &[u32] = &[
    4020, 4021, 4024, 4025, // Prime Battle Solution, (Guide)
    4030, 4031, 4032, 4033, 4040, // Everful Nostrum
    4041, 4042, 4043, 4044, 4045, // Multi-Nostrum
    6090, 6091, 6092, // Blessing of Wisdom
];
const NOCTENIUM_BUFFS: &[u32] = &[5010009];
const STRONGER_THAN_NOCTENIUM: &[u32] = &[920, 921, 922];
const REVIVE_PROTECTION: u32 = 1134;
const PHOENIX: u32 = 6007;
/// A buff with more time left than this is left alone.
const REFRESH_BELOW_MS: u128 = 60_000;

pub(crate) fn defaults() -> Value {
    json!({
        "enabled": true,
        // "power" or "crit". Not in the original.
        "multi_nostrum": "crit",
        // Saved and shown by the original, but nothing in it ever reads this.
        "hide_duration": true,
        "hide_message": true,
        "keep_resurrection_invincibility": false,
        "dungeon_only": false,
        "civil_unrest": false,
        "interval": 1000,
    })
}

fn our_items() -> impl Iterator<Item = i64> {
    [NOSTRUM, &[MULTI_POWER, MULTI_CRIT], NOCTENIUM].into_iter().flatten().copied()
}

/// Where one of our items is on the premium item bar.
#[derive(Clone, Copy, Serialize, Deserialize)]
struct Slot {
    set: i64,
    slot: i64,
    id: i64,
}
#[derive(Default)]
struct State {
    /// One entry per item, the one seen last at the end.
    slots: Vec<Slot>,
    /// Our items that this game has, with their required level. Empty until the
    /// game answers, and then nothing is used or hidden.
    items: BTreeMap<i64, Option<f64>>,
    timer: Option<u64>,
}
impl State {
    fn slot(&self, items: &[i64]) -> Option<(Slot, Option<f64>)> {
        self.slots
            .iter()
            .rev()
            .filter(|slot| items.contains(&slot.id))
            .find_map(|slot| Some((*slot, *self.items.get(&slot.id)?)))
    }
    /// The chosen Multi-Nostrum, or whichever nostrum there is without it.
    fn nostrum(&self, power: bool) -> Option<(Slot, Option<f64>)> {
        let (chosen, other) = if power { (MULTI_POWER, MULTI_CRIT) } else { (MULTI_CRIT, MULTI_POWER) };
        [&[chosen][..], &[other], NOSTRUM].into_iter().find_map(|items| self.slot(items))
    }
}
struct Nostrum {
    state: Mutex<State>,
    lookup: Mutex<Option<Ticket>>,
    settings: Arc<Settings>,
    settings_seen: AtomicU64,
    model: Arc<Model>,
    game: Arc<GameState>,
    runtime: Runtime,
    owner: Owner,
}
impl Nostrum {
    fn stop(&self) {
        if let Some(timer) = self.state.lock().unwrap().timer.take() {
            self.runtime.clone().cancel_timer(timer);
        }
    }
    /// Check again and again, first after one full wait.
    fn start(self: &Arc<Self>) -> Result<()> {
        self.stop();
        let wait = timeout(number(&self.settings.data_shared()["interval"]));
        let weak = Arc::downgrade(self);
        let timer = self.runtime.clone().timer(
            &self.owner,
            wait,
            Some(wait),
            move |_, dispatch, _| match weak.upgrade() {
                Some(this) => this.use_items(dispatch),
                None => Ok(()),
            },
        )?;
        self.state.lock().unwrap().timer = Some(timer);
        Ok(())
    }
    /// A change from the settings page starts a new wait, like the original's window.
    fn follow_settings(self: &Arc<Self>) -> Result<()> {
        let revision = self.settings.revision();
        if self.settings_seen.swap(revision, Ordering::AcqRel) != revision
            && self.state.lock().unwrap().timer.is_some()
        {
            self.start()?;
        }
        Ok(())
    }
    fn receive_items(&self) -> Result<()> {
        let mut lookup = self.lookup.lock().unwrap();
        let Some(reply) = lookup.as_ref().and_then(Ticket::poll) else {
            return Ok(());
        };
        *lookup = None;
        let rows = reply
            .map_err(anyhow::Error::msg)
            .context("True Everful Nostrum could not look up its items")?;
        self.state.lock().unwrap().items = rows
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|row| {
                let row = &row["attributes"];
                Some((row["id"].as_i64()?, row.get("requiredLevel").map(number)))
            })
            .collect();
        Ok(())
    }
    fn remember(&self, sets: &Value) {
        let mut state = self.state.lock().unwrap();
        for set in sets.as_array().into_iter().flatten() {
            for entry in set["inventory"].as_array().into_iter().flatten() {
                let (Some(set), Some(slot), Some(id)) =
                    (set["id"].as_i64(), entry["slot"].as_i64(), entry["id"].as_i64())
                else {
                    continue;
                };
                if entry["type"] == 1 && our_items().any(|item| item == id) {
                    state.slots.retain(|slot| slot.id != id);
                    state.slots.push(Slot { set, slot, id });
                }
            }
        }
    }
    fn use_items(&self, dispatch: &mut Dispatch) -> Result<()> {
        let (nostrum, noctenium) = {
            let power = self.settings.data_shared()["multi_nostrum"] == "power";
            let state = self.state.lock().unwrap();
            (state.nostrum(power), state.slot(NOCTENIUM))
        };
        if nostrum.is_none() && noctenium.is_none() {
            return Ok(());
        }
        let on = |key| self.settings.enabled(key);
        let me = &self.model.me;
        if !on("enabled")
            || on("dungeon_only") && !me.in_dungeon()
            || !on("civil_unrest") && me.in_civil_unrest()
        {
            return Ok(());
        }
        let game = self.game.snapshot();
        let character = me.snapshot();
        if game.state != GameStateKind::Ingame
            || game.loading
            || !truthy(&character["alive"])
            || me.mounted()
            || me.in_battleground()
            || self.model.contract.active()
        {
            return Ok(());
        }
        let left = |buff: u32| me.abnormality(buff).map_or(0, |(_, left)| left);
        let any_above = |buffs: &[u32], ms| buffs.iter().any(|buff| left(*buff) > ms);
        let level = number(&character["level"]);
        let mut use_slot = |item: Option<(Slot, Option<f64>)>| -> Result<()> {
            let Some((slot, required)) = item else {
                return Ok(());
            };
            if required.is_some_and(|required| level < required) {
                return Ok(());
            }
            packet::send(
                dispatch,
                "C_USE_PREMIUM_SLOT",
                1,
                json!({"set":slot.set,"slot":slot.slot,"type":1,"id":slot.id}),
            )?;
            Ok(())
        };
        // Taking nostrum would end these. Phoenix is always kept, whatever the setting says.
        let keep_revive = left(PHOENIX) > 0
            || on("keep_resurrection_invincibility") && left(REVIVE_PROTECTION) > 0;
        if !any_above(NOSTRUM_BUFFS, REFRESH_BELOW_MS) && !keep_revive {
            use_slot(nostrum)?;
        }
        if !any_above(STRONGER_THAN_NOCTENIUM, 0) && !any_above(NOCTENIUM_BUFFS, REFRESH_BELOW_MS) {
            use_slot(noctenium)?;
        }
        Ok(())
    }
    /// The game's own message about using one of our items, or having to wait for it.
    fn is_item_message(&self, dispatch: &Dispatch, message: &str) -> bool {
        let state = self.state.lock().unwrap();
        !state.items.is_empty()
            && dispatch.parse_system_message(message).is_ok_and(|message| {
                matches!(
                    message.id.as_str(),
                    "SMT_ITEM_USED" | "SMT_CANT_USE_ITEM_COOLTIME"
                ) && message.tokens.get("ItemName").is_some_and(|name| {
                    state.items.keys().any(|id| *name == format!("@item:{id}"))
                })
            })
    }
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
        .context("True Everful Nostrum requires native game state")?;
    model.initialize(dispatch, "me.abnormalities")?;
    model.initialize(dispatch, "contract")?;
    let settings = services.settings.get(ID)?;
    let items: Vec<_> = our_items().collect();
    let lookup = services.client.as_ref().and_then(|client| {
        let request = Request {
            query: "/ItemData/Item@id=?/".into(),
            arguments: json!([items]),
            find_all: true,
            children: false,
            attribute_filter: json!(["id", "requiredLevel"]),
        };
        client
            .queries
            .request(client.client_id, owner, request, 30_000)
            .map_err(|error| runtime.record_error(format!("True Everful Nostrum: {error:#}")))
            .ok()
    });
    let this = Arc::new(Nostrum {
        state: Mutex::default(),
        lookup: Mutex::new(lookup),
        settings_seen: AtomicU64::new(settings.revision()),
        settings: settings.clone(),
        model,
        game: services.game.clone(),
        runtime: runtime.clone(),
        owner: owner.clone(),
    });
    let source = this.clone();
    runtime.hook_parsed_readonly(
        owner,
        dispatch,
        "S_PREMIUM_SLOT_DATALIST",
        2,
        HookOptions::default(),
        move |_, event, _, _| {
            source.remember(&event.get("sets").map_or(Value::Null, value));
            None
        },
    )?;
    let source = this.clone();
    runtime.hook_event(
        owner,
        dispatch,
        "S_PREMIUM_SLOT_OFF",
        HookOptions::default(),
        move |_, _| {
            source.state.lock().unwrap().slots.clear();
            None
        },
    )?;
    let source = this.clone();
    runtime.hook_lazy_cow(
        owner,
        dispatch,
        "S_SYSTEM_MESSAGE",
        1,
        HookOptions::default(),
        move |dispatch, view, _, _| {
            if !source.settings.enabled("hide_message") {
                return CowHookOutcome::Pass;
            }
            match view.parsed(dispatch).ok().and_then(|event| event.get("message")) {
                Some(FieldValue::String(message)) if source.is_item_message(dispatch, message) => {
                    CowHookOutcome::Silenced
                }
                _ => CowHookOutcome::Pass,
            }
        },
    )?;
    // Coming back to life starts a new wait, so buffs that come with it (such as
    // Phoenix) are there before the next check.
    for signal in ["game.enter_game", "game.me.resurrect"] {
        let source = this.clone();
        runtime.on(owner, signal, false, move |_, _, _| source.start())?;
    }
    let source = this.clone();
    runtime.on(owner, "game.leave_game", false, move |_, _, _| {
        source.stop();
        source.state.lock().unwrap().slots.clear();
        Ok(())
    })?;
    let prefix = services.label(ID, "TEN");
    let bank = services.settings.clone();
    let source = this.clone();
    runtime.register_command(owner, &["ten"], move |_, dispatch, args| {
        let enabled = match args.first().map(|word| word.to_lowercase()).as_deref() {
            Some("on") => true,
            Some("off") => false,
            _ => {
                bank.request_window(ID);
                return Ok(Value::Null);
            }
        };
        // Unlike a change on the page, this does not start a new wait.
        source.follow_settings()?;
        source.settings.change("enabled", json!(enabled), true)?;
        source
            .settings_seen
            .store(source.settings.revision(), Ordering::Release);
        chat.message(
            dispatch,
            Some(&prefix),
            if enabled { "enabled" } else { "disabled" },
        )?;
        Ok(Value::Null)
    })?;
    let polled = this.clone();
    let saved = this.clone();
    Ok(Port {
        owner: owner.clone(),
        settings: Some(settings),
        save: true,
        cleanup: None,
        poll: Some(Arc::new(move |_| {
            polled.receive_items()?;
            polled.follow_settings()
        })),
        // The game sends the premium item bar only once, so a reload keeps it.
        save_state: Some(Arc::new(move || {
            let state = saved.state.lock().unwrap();
            json!({"slots":state.slots,"running":state.timer.is_some()})
        })),
        restore_state: Some(Arc::new(move |old| {
            if let Ok(slots) = serde_json::from_value(old["slots"].clone()) {
                this.state.lock().unwrap().slots = slots;
            }
            if old["running"] == true {
                if let Err(error) = this.start() {
                    this.runtime.record_error(format!("True Everful Nostrum: {error:#}"));
                }
            }
        })),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What `raw` becomes in memory and on disk when the mod loads it.
    fn load(raw: Option<Value>) -> Value {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("config.json");
        if let Some(raw) = raw {
            std::fs::write(&file, raw.to_string()).unwrap();
        }
        let settings = Settings::load(&file, ID).unwrap();
        settings.save().unwrap();
        let saved: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
        assert_eq!((saved["version"].as_f64(), &saved["data"]), (Some(3.), &settings.data()));
        settings.data()
    }

    #[test]
    fn saved_settings_of_every_version_are_kept_like_in_the_original() {
        assert_eq!(load(None), defaults());
        let mine = json!({
            "enabled":false,"multi_nostrum":"power","hide_duration":false,"hide_message":false,"keep_resurrection_invincibility":true,
            "dungeon_only":true,"civil_unrest":true,"interval":750
        });
        assert_eq!(load(Some(json!({"version":3,"data":mine}))), mine);
        // Files from before the choice get the usual one, whatever their version.
        for version in 1..=3 {
            let mut old = mine.clone();
            old.as_object_mut().unwrap().remove("multi_nostrum");
            let loaded = load(Some(json!({"version":version,"data":old})));
            assert_eq!((&loaded["multi_nostrum"], &loaded["interval"]), (&json!("crit"), &json!(750)), "{version}");
        }
        // Newer switches start off, whatever an older file says about them.
        let mut second = mine.clone();
        second["civil_unrest"] = json!(false);
        assert_eq!(load(Some(json!({"version":2,"data":mine}))), second);
        let mut first = second.clone();
        first["dungeon_only"] = json!(false);
        assert_eq!(load(Some(json!({"version":1,"data":mine}))), first);
        // The oldest files have no version. What they don't say is filled in.
        let mut oldest = defaults();
        oldest["interval"] = json!(2000);
        oldest["hide_duration"] = json!(false);
        assert_eq!(load(Some(json!({"interval":2000,"hide_duration":false}))), oldest);
    }

    #[test]
    fn the_release_comes_with_the_original_settings() {
        let shipped: Value = serde_json::from_str(include_str!(
            "../../release/modules/true-everful-nostrum/config.json"
        ))
        .unwrap();
        assert_eq!(shipped, json!({"version":3,"data":defaults()}));
    }

    #[test]
    fn the_original_folder_has_no_settings_file_and_counts_as_on() {
        use crate::frontend::saved_features::setting;
        let mods = tempfile::tempdir().unwrap();
        assert_eq!(setting(mods.path(), ID), Some(true));
        std::fs::create_dir(mods.path().join(ID)).unwrap();
        std::fs::write(mods.path().join(ID).join("config.json"), r#"{"enabled":false}"#).unwrap();
        assert_eq!(setting(mods.path(), ID), Some(false));
    }
}
