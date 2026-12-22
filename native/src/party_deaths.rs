//! Party Deaths Notifier, by SaltyMonkey: a beam of light where a party member died.
//!
//! A beam is a dropped item that only this player sees and nobody can pick up.
use crate::{
    chat::Chat,
    game_model::{fields, Model},
    packet,
    ports::{Port, Services},
    runtime::{Owner, Runtime},
    settings::Settings,
};
use anyhow::{Context, Result};
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use toolbox_core::{Dispatch, FieldValue, HookFilter, HookOptions};

pub(crate) const ID: &str = "party-deaths-notifier";

/// The settings a fresh install starts with. The original starts switched on.
pub(crate) const SETTINGS: &str =
    include_str!("../../release/modules/party-deaths-notifier/settings/settings.json");

pub(crate) fn defaults() -> Value {
    let mut file: Value = serde_json::from_str(SETTINGS).expect("Compiled settings");
    file["data"].take()
}

/// The beam of a player, from a packet or a party member.
fn beam(player: &Value) -> Option<u64> {
    Some(player["serverId"].as_u64()? << 32 | player["playerId"].as_u64()?)
}

struct Beams {
    /// The beams that are there now, oldest first.
    placed: Mutex<Vec<u64>>,
    settings: Arc<Settings>,
    model: Arc<Model>,
    runtime: Runtime,
}
impl Beams {
    fn any(&self) -> bool {
        !self.placed.lock().unwrap().is_empty()
    }
    /// Whether a death could get a beam right now.
    fn watching(&self) -> bool {
        self.settings.enabled("enabled") && self.model.party.in_party()
    }
    fn item(&self, class: &Value) -> Value {
        let settings = self.settings.data_shared();
        let class = class.as_i64().filter(|_| self.settings.enabled("classBasedBeams"));
        settings["beamsStyle"][match class {
            Some(1 | 10) => "tank",
            Some(6 | 7) => "healer",
            _ => "default",
        }]
        .clone()
    }
    fn despawn(dispatch: &mut Dispatch, beam: u64) -> Result<()> {
        packet::send(dispatch, "S_DESPAWN_DROPITEM", 4, json!({"gameId":beam})).map(drop)
    }
    fn remove(&self, dispatch: &mut Dispatch, player: &Value) -> Result<()> {
        let Some(beam) = beam(player) else {
            return Ok(());
        };
        {
            let mut placed = self.placed.lock().unwrap();
            let Some(index) = placed.iter().position(|known| *known == beam) else {
                return Ok(());
            };
            placed.remove(index);
        }
        Self::despawn(dispatch, beam)
    }
    fn place(&self, dispatch: &mut Dispatch, player: &Value, class: &Value, loc: &Value) -> Result<()> {
        let Some(beam) = beam(player) else {
            return Ok(());
        };
        self.remove(dispatch, player)?;
        let mut loc = loc.clone();
        loc["z"] = json!(loc["z"].as_f64().unwrap_or_default() - 35.);
        let version = if dispatch.major_patch_version >= 99 { 9 } else { 8 };
        packet::send(
            dispatch,
            "S_SPAWN_DROPITEM",
            version,
            json!({
                "gameId": beam,
                "loc": loc,
                "item": self.item(class),
                "amount": 1,
                "expiry": 99999,
                "owners": [self.model.me.snapshot()["playerId"]],
            }),
        )?;
        self.placed.lock().unwrap().push(beam);
        Ok(())
    }
    fn clear(&self, dispatch: &mut Dispatch) -> Result<()> {
        let placed = std::mem::take(&mut *self.placed.lock().unwrap());
        placed.into_iter().try_for_each(|beam| Self::despawn(dispatch, beam))
    }
    fn note(&self, result: Result<()>) {
        if let Err(error) = result {
            self.runtime.record_error(format!("Party Deaths Notifier: {error:#}"));
        }
    }
    /// Someone was seen dead, or alive again, or went away.
    fn packet(&self, dispatch: &mut Dispatch, name: &str, event: &Value) -> Result<()> {
        if name == "S_PARTY_MEMBER_STAT_UPDATE" {
            return if event["alive"] == 0 { Ok(()) } else { self.remove(dispatch, event) };
        }
        let member = event["gameId"].as_u64().and_then(|id| self.model.party.member(id));
        let Some(member) = member else {
            return Ok(());
        };
        match name {
            "S_DEAD_LOCATION" => self.place(dispatch, &member, &member["class"], &event["loc"]),
            "S_SPAWN_USER" if event["alive"] == false => {
                self.place(dispatch, event, &member["class"], &event["loc"])
            }
            // Someone who only went out of view keeps the beam.
            "S_DESPAWN_USER" if event["type"] != 1 => self.remove(dispatch, &member),
            _ => Ok(()),
        }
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
        .context("Party Deaths Notifier requires native game state")?;
    model.initialize(dispatch, "party")?;
    let settings = services.settings.get(ID)?;
    let beams = Arc::new(Beams {
        placed: Mutex::default(),
        settings: settings.clone(),
        model,
        runtime: runtime.clone(),
    });
    for signal in ["game.enter_game", "game.leave_game", "game.enter_loading_screen", "game.party.leave"] {
        let this = beams.clone();
        runtime.on(owner, signal, false, move |_, dispatch, _| this.clear(dispatch))?;
    }
    for signal in ["game.party.member_kick", "game.party.member_leave"] {
        let this = beams.clone();
        runtime.on(owner, signal, false, move |_, dispatch, event| {
            this.remove(dispatch, &event[0])
        })?;
    }
    let patch = dispatch.major_patch_version;
    // The last value: whether the packet can put up a beam, and not only take one away.
    for (name, version, places) in [
        ("S_PARTY_MEMBER_STAT_UPDATE", if patch >= 108 { 4 } else { 3 }, false),
        ("S_DEAD_LOCATION", 2, true),
        ("S_SPAWN_USER", if patch >= 101 { 17 } else { 16 }, true),
        ("S_DESPAWN_USER", 3, false),
    ] {
        let this = beams.clone();
        runtime.hook_lazy_readonly(
            owner,
            dispatch,
            name,
            version,
            HookOptions::default(),
            move |dispatch, view, _, _| {
                // Most of these packets have nothing to do with a beam.
                if if places { this.watching() } else { this.any() } {
                    let names = ["gameId", "serverId", "playerId", "loc", "alive", "type"];
                    let event = view.parsed(dispatch).map(|event| fields(event, &names));
                    this.note(event.and_then(|event| this.packet(dispatch, name, &event)));
                }
                None
            },
        )?;
    }
    let this = beams.clone();
    runtime.hook_parsed_readonly(
        owner,
        dispatch,
        "C_TRY_LOOT_DROPITEM",
        4,
        HookOptions {
            order: 999999.,
            filter: HookFilter { fake: None, ..Default::default() },
            once: false,
        },
        move |_, event, _, _| match event.get("gameId") {
            Some(FieldValue::UInt64(id)) if this.placed.lock().unwrap().contains(id) => Some(false),
            _ => None,
        },
    )?;
    let prefix = services.label(ID, "PDN");
    let this = beams.clone();
    runtime.register_command(owner, &["pdn"], move |_, dispatch, args| {
        let state = |key| Ok::<_, anyhow::Error>(if this.settings.toggle(key, true)? { "en" } else { "dis" });
        let message = match args.first().map(|word| word.to_lowercase()).as_deref() {
            None => format!("Marking new targets were {}abled", state("enabled")?),
            Some("clear") => {
                this.clear(dispatch)?;
                "All beams were forcefully removed!".into()
            }
            Some("class") => format!("Class based beams were {}abled", state("classBasedBeams")?),
            Some(_) => return Ok(Value::Null),
        };
        chat.message(dispatch, Some(&prefix), &message)?;
        Ok(Value::Null)
    })?;
    let saved = beams.clone();
    Ok(Port {
        owner: owner.clone(),
        settings: Some(settings),
        save: false,
        cleanup: None,
        poll: None,
        // Beams stay on the screen during a reload, so they have to be known afterwards.
        save_state: Some(Arc::new(move || json!(*saved.placed.lock().unwrap()))),
        restore_state: Some(Arc::new(move |old| {
            if let Ok(placed) = serde_json::from_value(old) {
                *beams.placed.lock().unwrap() = placed;
            }
        })),
    })
}
