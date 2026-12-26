//! Auto Pet: summons and feeds your pet, and uses its buff for you.
use toolbox_plugin::{
    chat::Chat,
    game_model::{Container, Model},
    packet,
    ports::{Millis, Port, Services},
    runtime::{Owner, Runtime},
    settings::Settings,
};
use anyhow::{Context, Result};
use serde_json::{json, Value};
use std::{
    fs,
    path::Path,
    sync::{Arc, Mutex},
};
use toolbox_plugin::{Dispatch, HookFilter, HookOptions, ParsedHookOutcome};
#[derive(Clone)]
struct Servant {
    id: f64,
    unique: f64,
    name: String,
}
impl Servant {
    fn new(info: &Value) -> Self {
        Self {
            id: info
                .get("id")
                .map(toolbox_plugin::js_number::number)
                .unwrap_or(f64::NAN),
            unique: info
                .get("dbid")
                .map(toolbox_plugin::js_number::number)
                .unwrap_or(f64::NAN),
            name: info["name"].as_str().unwrap_or("undefined").into(),
        }
    }
    fn saved(&self) -> Value {
        json!({"name":self.name,"id":toolbox_plugin::js_number::display(self.id),"dbid":toolbox_plugin::js_number::display(self.unique)})
    }
}
struct State {
    character: Option<String>,
    location: Option<toolbox_plugin::Vec3>,
    direction: Option<f64>,
    game_id: Value,
    summoned: bool,
    new: Option<Servant>,
    main: Option<Servant>,
    skill_timeout: Option<u64>,
    summon_interval: Option<u64>,
    cooldown: bool,
    first: bool,
}
fn vec3_to_value(loc: Option<toolbox_plugin::Vec3>) -> Value {
    loc.map(|v| json!({"x": v.x, "y": v.y, "z": v.z}))
        .unwrap_or(Value::Null)
}
fn value_to_vec3(value: &Value) -> Option<toolbox_plugin::Vec3> {
    Some(toolbox_plugin::Vec3 {
        x: value.get("x")?.as_f64()?,
        y: value.get("y")?.as_f64()?,
        z: value.get("z")?.as_f64()?,
    })
}
fn dir_to_value(w: Option<f64>) -> Value {
    w.map(|v| json!(v)).unwrap_or(Value::Null)
}
pub struct AutoPet {
    state: Mutex<State>,
    runtime: Runtime,
    owner: Owner,
    settings: Arc<Settings>,
    model: Arc<Model>,
    chat: Arc<Chat>,
    prefix: String,
    major: u32,
}
fn install(
    root: &Path,
    runtime: &mut Runtime,
    owner: &Owner,
    dispatch: &mut Dispatch,
    chat: Arc<Chat>,
    _clock: Millis,
    services: &Services,
) -> Result<Port> {
    let model = services
        .model
        .clone()
        .context("Auto Pet requires native game state")?;
    model.initialize(dispatch, "inventory")?;
    for (name, version) in [
        ("C_REQUEST_SPAWN_SERVANT", 1),
        ("C_REQUEST_SPAWN_SERVANT", 2),
        ("C_START_SERVANT_ACTIVE_SKILL", 1),
        ("C_START_SERVANT_ACTIVE_SKILL", 2),
        ("S_START_COOLTIME_SERVANT_SKILL", 1),
        ("S_UPDATE_SERVANT_INFO", 1),
    ] {
        let definition = fs::read_to_string(
            root.join("modules/auto-pet/defs")
                .join(format!("{name}.{version}.def")),
        )?;
        dispatch.add_definition(name, version, &definition, false)?;
    }
    let settings = services.settings.get("auto-pet")?;
    let prefix = services
        .labels
        .get("auto-pet")
        .cloned()
        .filter(|prefix| !prefix.is_empty())
        .unwrap_or("Auto Pet".into());
    let major = dispatch.major_patch_version();
    let source = Arc::new(AutoPet {
        state: Mutex::new(State {
            character: None,
            location: None,
            direction: None,
            game_id: Value::Null,
            summoned: false,
            new: None,
            main: None,
            skill_timeout: None,
            summon_interval: None,
            cooldown: false,
            first: false,
        }),
        runtime: runtime.clone(),
        owner: owner.clone(),
        settings: settings.clone(),
        model,
        chat,
        prefix,
        major,
    });
    let pet = source.clone();
    let login_version = if major >= 114 { 15 } else { 14 };
    runtime.hook_parsed(
        owner,
        dispatch,
        "S_LOGIN",
        login_version,
        HookOptions::default(),
        move |_, event, _, _| {
            let values = toolbox_plugin::game_model::packet(event);
            let key = format!("{}_{}", values["playerId"], values["serverId"]);
            let servant_key = pet.key();
            let saved_main = pet.settings.data()["servantsList"]
                .get(&servant_key)
                .map(Servant::new);
            pet.reset_session(true);
            {
                let mut state = pet.state.lock().unwrap();
                state.character = Some(key.clone());
                state.main = saved_main;
            }
            let _ = pet.settings.mutate(false, |data| {
                if data["characters"].get(&key).is_none() {
                    data["characters"][key] =
                        json!({"name":values["name"],"enabled":true,"bondSkill":null});
                }
                Ok(())
            });
            ParsedHookOutcome::Pass
        },
    )?;
    let pet = source.clone();
    runtime.hook_parsed(
        owner,
        dispatch,
        "S_USER_CHANGE_NAME",
        1,
        HookOptions::default(),
        move |_, event, _, _| {
            let event = toolbox_plugin::game_model::packet(event);
            if event["gameId"]
                .as_u64()
                .is_some_and(|id| pet.model.me.is(id))
            {
                let key = pet.character();
                let _ = pet.settings.mutate(false, |data| {
                    if data["characters"].get(&key).is_some() {
                        data["characters"][&key]["name"] = event["name"].clone();
                    }
                    Ok(())
                });
            }
            ParsedHookOutcome::Pass
        },
    )?;
    let pet = source.clone();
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
            let (loc, dir) = match (loc_fields, view.flat()) {
                (Some((f_loc, f_w)), Some(reader)) => {
                    (reader.read_vec3(f_loc), reader.read_f64(f_w))
                }
                _ => match view.parsed(dispatch) {
                    Ok(event) => (
                        event.get("loc").and_then(|v| match v {
                            toolbox_plugin::FieldValue::Vec3(v)
                            | toolbox_plugin::FieldValue::Vec3fa(v) => Some(*v),
                            _ => None,
                        }),
                        event.get("w").and_then(|v| match v {
                            toolbox_plugin::FieldValue::Angle(v)
                            | toolbox_plugin::FieldValue::Double(v) => Some(*v),
                            toolbox_plugin::FieldValue::Float(v) => Some(f64::from(*v)),
                            _ => None,
                        }),
                    ),
                    Err(_) => return None,
                },
            };
            let mut state = pet.state.lock().unwrap();
            state.location = loc;
            state.direction = dir;
            None
        },
    )?;
    let pet = source.clone();
    runtime.hook_parsed(
        owner,
        dispatch,
        "S_REQUEST_DESPAWN_SERVANT",
        1,
        HookOptions::default(),
        move |_, event, _, _| {
            let event = toolbox_plugin::game_model::packet(event);
            let mut state = pet.state.lock().unwrap();
            if event["gameId"] == state.game_id {
                state.summoned = false;
                state.game_id = Value::Null;
                state.new = None;
                if event["despawnType"] == 0 {
                    state.first = true;
                }
            }
            ParsedHookOutcome::Pass
        },
    )?;
    let pet = source.clone();
    runtime.hook_parsed(
        owner,
        dispatch,
        "S_REQUEST_SPAWN_SERVANT",
        4,
        HookOptions::default(),
        move |dispatch, event, _, _| {
            let event = Value::Object(toolbox_plugin::game_model::packet(event));
            if !event["ownerId"]
                .as_u64()
                .is_some_and(|id| pet.model.me.is(id))
            {
                return ParsedHookOutcome::Pass;
            }
            let key = pet.key();
            let saved_main = pet.settings.data()["servantsList"]
                .get(&key)
                .map(Servant::new);
            let (notify, old_timer) = {
                let mut state = pet.state.lock().unwrap();
                let old_timer = state.summon_interval.take();
                state.first = false;
                if state.main.is_none() {
                    state.main = saved_main;
                }
                let servant = Servant::new(&event);
                let notify = state.main.as_ref().is_none_or(|main| main.id != servant.id);
                state.new = Some(servant);
                state.summoned = true;
                state.game_id = event["gameId"].clone();
                (notify, old_timer)
            };
            if let Some(timer) = old_timer {
                pet.runtime.clone().cancel_timer(timer);
            }
            if notify {
                let _ = pet.message(
                    dispatch,
                    &format!(
                        "Use 'pet save' to save <font color=\"#30e785\">\"{}\"</font> as your default pet",
                        event["name"].as_str().unwrap_or("undefined")
                    ),
                );
            }
            if pet.allowed() {
                let _ = pet.use_skill(dispatch);
            }
            ParsedHookOutcome::Pass
        },
    )?;
    let pet = source.clone();
    runtime.hook_parsed(
        owner,
        dispatch,
        "C_START_SERVANT_ACTIVE_SKILL",
        if major >= 100 {
            2
        } else {
            1
        },
        HookOptions {
            filter: HookFilter {
                fake: None,
                ..Default::default()
            },
            ..Default::default()
        },
        move |_, event, _, _| {
            let key = pet.character();
            let _ = pet.settings.mutate(false, |data| {
                anyhow::ensure!(
                    data["characters"].get(&key).is_some(),
                    "Character pet configuration is unavailable"
                );
                data["characters"][&key]["bondSkill"] = event
                    .get("skill")
                    .map(toolbox_plugin::game_model::value)
                    .unwrap_or(Value::Null);
                Ok(())
            });
            ParsedHookOutcome::Pass
        },
    )?;
    let pet = source.clone();
    runtime.hook_parsed(
        owner,
        dispatch,
        "S_START_COOLTIME_SERVANT_SKILL",
        1,
        HookOptions::default(),
        move |_, event, _, _| {
            let old = {
                let mut state = pet.state.lock().unwrap();
                state.cooldown = true;
                state.skill_timeout.take()
            };
            if let Some(timer) = old {
                pet.runtime.clone().cancel_timer(timer);
            }
            if pet.allowed() {
                let delay = event
                    .get("cooltime")
                    .map(toolbox_plugin::game_model::value)
                    .map(|value| toolbox_plugin::js_number::number(&value))
                    .unwrap_or(f64::NAN)
                    + 100.0;
                let weak = Arc::downgrade(&pet);
                if let Ok(timer) = pet.runtime.clone().timer(
                    &pet.owner,
                    toolbox_plugin::js_number::timeout(delay),
                    None,
                    move |_, dispatch, _| {
                        if let Some(pet) = weak.upgrade() {
                            {
                                let mut state = pet.state.lock().unwrap();
                                state.cooldown = false;
                                state.skill_timeout = None;
                            }
                            if pet.allowed() {
                                pet.use_skill(dispatch)?;
                            }
                        }
                        Ok(())
                    },
                ) {
                    pet.state.lock().unwrap().skill_timeout = Some(timer);
                }
            }
            ParsedHookOutcome::Pass
        },
    )?;
    for (name, first) in [("game.enter_game", true), ("game.leave_game", false)] {
        let pet = source.clone();
        runtime.on(owner, name, false, move |_, _, _| {
            pet.reset_session(first);
            if !first {
                pet.state.lock().unwrap().character = None;
            }
            Ok(())
        })?;
    }
    let pet = source.clone();
    runtime.on(owner, "game.me.resurrect", false, move |_, dispatch, _| {
        if pet.allowed() {
            pet.use_skill(dispatch)?;
        }
        Ok(())
    })?;
    let pet = source.clone();
    runtime.hook_parsed(
        owner,
        dispatch,
        "S_UPDATE_SERVANT_INFO",
        1,
        HookOptions::default(),
        move |dispatch, event, _, _| {
            let event = toolbox_plugin::game_model::packet(event);
            let state = pet.state.lock().unwrap();
            let unique = state.main.as_ref().map(|main| main.unique);
            let matches = unique.is_some_and(|unique| {
                unique.is_finite()
                    && unique >= 0.0
                    && unique < 18446744073709551616.0
                    && event["dbid"].as_u64() == Some(unique as u64)
            });
            let summoned = state.summoned;
            drop(state);
            let energy = toolbox_plugin::js_number::number(&event["energy"]) / 300.0 * 100.0;
            if matches
                && pet.settings.enabled("enabled")
                && summoned
                && !pet.model.me.in_combat()
                && energy <= toolbox_plugin::js_number::number(&pet.settings.data()["feedWhenBelow"])
            {
                if let Err(error) = pet.feed(dispatch) {
                    pet.runtime.record_error(format!("Auto Pet: {error:#}"));
                }
            }
            ParsedHookOutcome::Pass
        },
    )?;
    let pet = source.clone();
    runtime.hook_event(
        owner,
        dispatch,
        "S_VISIT_NEW_SECTION",
        HookOptions::default(),
        move |dispatch, _| {
            let first = pet.state.lock().unwrap().first;
            if pet.settings.enabled("enabled") && first {
                let _ = pet.summon(dispatch);
            }
            None
        },
    )?;
    let pet = source.clone();
    runtime.register_command(owner, &["pet"], move |_, dispatch, args| {
        pet.command(dispatch, args)?;
        Ok(Value::Null)
    })?;
    let polled = source.clone();
    let saved = source.clone();
    let restored = source.clone();
    Ok(Port {
        owner: owner.clone(),
        settings: Some(settings),
        save: true,
        cleanup: Some(Arc::new(move || {
            let _ = &source;
        })),
        poll: Some(Arc::new(move |_| {
            if !polled.settings.enabled("enabled") {
                let timer = polled.state.lock().unwrap().summon_interval.take();
                if let Some(timer) = timer {
                    polled.runtime.clone().cancel_timer(timer);
                }
            }
            Ok(())
        })),
        save_state: Some(Arc::new(move || {
            let state = saved.state.lock().unwrap();
            json!({
                "character": state.character,
                "location": vec3_to_value(state.location),
                "direction": dir_to_value(state.direction),
                "game_id": state.game_id,
                "summoned": state.summoned,
                "new": state.new.as_ref().map(Servant::saved),
                "main": state.main.as_ref().map(Servant::saved),
                "cooldown": state.cooldown,
                "first": state.first,
            })
        })),
        restore_state: Some(Arc::new(move |value| {
            let mut state = restored.state.lock().unwrap();
            state.character = value["character"].as_str().map(str::to_owned);
            state.location = value_to_vec3(&value["location"]);
            state.direction = value["direction"].as_f64();
            state.game_id = value["game_id"].clone();
            state.summoned = value["summoned"].as_bool().unwrap_or(false);
            state.new = value["new"].is_object().then(|| Servant::new(&value["new"]));
            state.main = value["main"].is_object().then(|| Servant::new(&value["main"]));
            state.cooldown = value["cooldown"].as_bool().unwrap_or(false);
            state.first = value["first"].as_bool().unwrap_or(false);
        })),
    })
}
impl AutoPet {
    fn character(&self) -> String {
        self.state
            .lock()
            .unwrap()
            .character
            .clone()
            .unwrap_or("null".into())
    }
    fn allowed(&self) -> bool {
        let key = self.character();
        let settings = self.settings.data();
        self.settings.enabled("enabled")
            && toolbox_plugin::settings::truthy(&settings["characters"][&key]["enabled"])
            && toolbox_plugin::settings::truthy(&settings["characters"][&key]["bondSkill"])
    }
    fn message(&self, dispatch: &mut Dispatch, message: &str) -> Result<()> {
        self.chat.message(dispatch, Some(&self.prefix), message)
    }
    fn key(&self) -> String {
        let me = self.model.me.snapshot();
        format!(
            "{}_{}",
            self.model.me.server_id(),
            me["playerId"]
        )
    }
    fn reset_session(&self, first: bool) {
        let (skill_timeout, summon_interval) = {
            let mut state = self.state.lock().unwrap();
            state.location = None;
            state.direction = None;
            state.game_id = Value::Null;
            state.summoned = false;
            state.new = None;
            state.main = None;
            state.cooldown = false;
            state.first = first;
            (state.skill_timeout.take(), state.summon_interval.take())
        };
        if let Some(timer) = skill_timeout {
            self.runtime.clone().cancel_timer(timer);
        }
        if let Some(timer) = summon_interval {
            self.runtime.clone().cancel_timer(timer);
        }
    }
    fn summon(self: &Arc<Self>, _dispatch: &mut Dispatch) -> Result<()> {
        let key = self.key();
        let settings = self.settings.data();
        let (should_start, old_timer) = {
            let mut state = self.state.lock().unwrap();
            state.main = settings["servantsList"].get(&key).map(Servant::new);
            let old = state.summon_interval.take();
            let should_start =
                state.main.is_some() && !state.summoned && self.settings.enabled("enabled");
            (should_start, old)
        };
        if let Some(timer) = old_timer {
            self.runtime.clone().cancel_timer(timer);
        }
        if !should_start {
            return Ok(());
        }
        let weak = Arc::downgrade(self);
        let timer =
            self.runtime
                .clone()
                .timer(&self.owner, 1500, Some(1500), move |_, dispatch, _| {
                    if let Some(pet) = weak.upgrade() {
                        let (cancel, current) = {
                            let mut state = pet.state.lock().unwrap();
                            if !pet.settings.enabled("enabled")
                                || state.summoned
                                || state.main.is_none()
                            {
                                (state.summon_interval.take(), None)
                            } else {
                                (None, state.main.clone())
                            }
                        };
                        if let Some(timer) = cancel {
                            pet.runtime.clone().cancel_timer(timer);
                        }
                        if let Some(main) = current {
                            packet::send(
                                dispatch,
                                "C_REQUEST_SPAWN_SERVANT",
                                if pet.major >= 100 { 2 } else { 1 },
                                json!({"servantId":main.id,"uniqueId":main.unique,"unk":0}),
                            )?;
                        }
                    }
                    Ok(())
                })?;
        self.state.lock().unwrap().summon_interval = Some(timer);
        Ok(())
    }
    fn use_skill(&self, dispatch: &mut Dispatch) -> Result<()> {
        let state = self.state.lock().unwrap();
        if !state.summoned || self.model.me.snapshot()["alive"] != true || state.cooldown {
            return Ok(());
        }
        let game_id = state.game_id.clone();
        let key = state.character.clone().unwrap_or("null".into());
        drop(state);
        packet::send(
            dispatch,
            "C_START_SERVANT_ACTIVE_SKILL",
            if self.major >= 100 { 2 } else { 1 },
            json!({"gameId":game_id,"skill":self.settings.data()["characters"][key]["bondSkill"]}),
        )?;
        Ok(())
    }
    fn feed(&self, dispatch: &mut Dispatch) -> Result<()> {
        let settings = self.settings.data();
        let foods = settings["petFood"]
            .as_array()
            .context("Invalid pet food list")?;
        let mut found = false;
        for food in foods {
            let id = food["id"].as_u64().context("Invalid pet-food ID")?;
            if let Some(item) = self.model.inventory.find(Container::BagOrPockets, &[id])? {
                found = true;
                let fields = item.lock().unwrap().fields.clone();
                let state = self.state.lock().unwrap();
                let location = vec3_to_value(state.location);
                let direction = dir_to_value(state.direction);
                drop(state);
                packet::send(
                    dispatch,
                    "C_USE_ITEM",
                    3,
                    json!({"gameId":self.model.me.snapshot()["gameId"],"id":fields["id"],"dbid":fields["dbid"],"target":0,"amount":1,"dest":0,"loc":location,"w":direction,"unk1":0,"unk2":0,"unk3":0,"unk4":true}),
                )?;
            }
        }
        if !found {
            self.message(dispatch, "You don't have any pet food in inventory!")?;
        }
        Ok(())
    }
    fn command(self: &Arc<Self>, dispatch: &mut Dispatch, args: &[String]) -> Result<()> {
        let command = args.first().map(|value| value.to_lowercase());
        match command.as_deref() {
            None => {
                let enabled = self.settings.toggle("enabled", true)?;
                self.message(
                    dispatch,
                    &format!(
                        "Auto Pet is now {}.",
                        if enabled {
                            "<font color=\"#5dce6a\">Enabled</font>"
                        } else {
                            "<font color=\"#dc4141\">Disabled</font>"
                        }
                    ),
                )?;
            }
            Some("save") => {
                let servant = self.state.lock().unwrap().new.clone();
                if let Some(servant) = servant {
                    let key = self.key();
                    self.settings.mutate(false, |data| {
                        data["servantsList"][key] = servant.saved();
                        Ok(())
                    })?;
                    self.message(
                        dispatch,
                        &format!(
                            "Saved <font color=\"#30e785\">\"{}\"</font> as your default pet.\"",
                            servant.name
                        ),
                    )?;
                    self.state.lock().unwrap().main = Some(servant);
                } else {
                    self.message(
                        dispatch,
                        "You must summon a pet first before you can save it.",
                    )?;
                }
            }
            Some("feed") => {
                let number = args
                    .get(1)
                    .map(|value| toolbox_plugin::js_number::number_string(value))
                    .unwrap_or(f64::NAN);
                if number.is_nan() || number >= 100.0 || number < 0.0 {
                    self.message(dispatch, "Pet Stamina % must be set between 1 and 99.")?;
                } else {
                    self.settings
                        .change("feedWhenBelow", json!(number), false)?;
                    self.message(
                        dispatch,
                        &format!(
                            "Auto feed is now set to <font color=\"#5da8ce\">{}%</font>",
                            toolbox_plugin::js_number::display(number)
                        ),
                    )?;
                }
            }
            Some("on") | Some("off") => {
                let enabled = command.as_deref() == Some("on");
                let key = self.character();
                let name = self.settings.data()["characters"][&key]["name"]
                    .as_str()
                    .context("Character pet configuration is unavailable")?
                    .to_owned();
                self.settings.mutate(false, |data| {
                    data["characters"][key]["enabled"] = json!(enabled);
                    Ok(())
                })?;
                self.message(dispatch,&format!("Module <font color=\"{}\">{}</font> for <font color=\"#00BFFF\">{name}</font>",if enabled{"#00FF00"}else{"#FF0000"},if enabled{"Enabled"}else{"Disabled"}))?;
            }
            Some("summon") => self.summon(dispatch)?,
            _ => {}
        }
        Ok(())
    }
}
toolbox_plugin::export!("auto-pet", toolbox_plugin_auto_pet, install);
