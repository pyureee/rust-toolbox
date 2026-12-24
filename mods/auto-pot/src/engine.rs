use toolbox_plugin::{
    chat::Chat,
    packet,
    ports::{Millis, Port, Services},
    runtime::{Owner, Runtime},
};
use crate::{hp_default, list_default, list_file, mp_default};
use anyhow::{Context, Result};
use serde_json::{json, Value};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex,
    },
};
use toolbox_plugin::{Dispatch, HookOptions, ParsedHookOutcome, RawHookOutcome};
struct State {
    config: Value,
    hp: Vec<(String, Value)>,
    mp: Vec<(String, Value)>,
    resurrect: Option<u64>,
    location: Value,
    direction: Value,
}
pub struct AutoPot {
    root: PathBuf,
    state: Mutex<State>,
    runtime: Runtime,
    owner: Owner,
    model: Arc<toolbox_plugin::game_model::Model>,
    game: Arc<toolbox_plugin::game::GameState>,
    chat: Arc<Chat>,
    prefix: String,
}
fn config_default() -> Value {
    json!({"enabled":true,"hp":false,"mp":true,"slaying":false,"notice":false,"delayafterRes":2000})
}
fn load(path: &Path, default: Value) -> Result<Value> {
    if let Ok(bytes) = fs::read(path) {
        if let Ok(value) = serde_json::from_slice(&bytes) {
            return Ok(value);
        }
    }
    fs::create_dir_all(path.parent().context("Missing potion settings parent")?)?;
    let mut staged = tempfile::NamedTempFile::new_in(path.parent().unwrap())?;
    staged.write_all(&serde_json::to_vec_pretty(&default)?)?;
    staged.persist(path)?;
    Ok(default)
}
fn sorted(value: Value) -> Result<Vec<(String, Value)>> {
    let mut values: Vec<_> = value
        .as_object()
        .context("Potion data must be an object")?
        .iter()
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect();
    values.sort_by_key(|(key, _)| key.parse::<u32>().ok());
    values.sort_by(|(_, a), (_, b)| {
        toolbox_plugin::js_number::number(&b["use_at"])
            .partial_cmp(&toolbox_plugin::js_number::number(&a["use_at"]))
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    Ok(values)
}
/// The item number inside a Shift-clicked item link.
fn linked_item(text: &str) -> Option<u32> {
    text.match_indices('#').find_map(|(start, _)| {
        let rest = &text[start + 1..];
        let end = rest.find(|c: char| !c.is_ascii_digit())?;
        rest[end..]
            .starts_with('@')
            .then(|| rest[..end].parse().ok())
            .flatten()
            .filter(|id| *id != 0)
    })
}
fn yes(value: &Value, key: &str) -> bool {
    toolbox_plugin::settings::truthy(&value[key])
}
fn comma(value: f64) -> String {
    let value = toolbox_plugin::js_number::display(value);
    let mut out = String::new();
    for (index, c) in value.chars().enumerate() {
        if index > 0 && (value.len() - index) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}
pub(crate) fn install(
    root: &Path,
    runtime: &mut Runtime,
    owner: &Owner,
    dispatch: &mut Dispatch,
    chat: Arc<Chat>,
    _clock: Millis,
    services: &Services,
) -> Result<Port> {
    let root = root.join("modules/auto-pot");
    let major = dispatch.major_patch_version();
    let model = services
        .model
        .clone()
        .context("Auto Potion requires native game state")?;
    model.initialize(dispatch, "inventory")?;
    model.initialize(dispatch, "contract")?;
    let prefix = services.label("auto-pot", "AutoPOT");
    let scope = Arc::new(AutoPot {
        state: Mutex::new(State {
            config: load(&root.join("config.json"), config_default())?,
            hp: sorted(load(&root.join("hp.json"), hp_default())?)?,
            mp: sorted(load(&root.join("mp.json"), mp_default())?)?,
            resurrect: None,
            location: Value::Null,
            direction: json!(0),
        }),
        root,
        runtime: runtime.clone(),
        owner: owner.clone(),
        model,
        game: services.game.clone(),
        chat,
        prefix,
    });
    runtime.hook_raw(
        owner,
        dispatch,
        "C_CONFIRM_UPDATE_NOTIFICATION",
        HookOptions::default(),
        |_, _, _, _, _, _| RawHookOutcome::Silenced,
    )?;
    for (name, version) in [("C_PLAYER_LOCATION", 5), ("S_SPAWN_ME", 3)] {
        let scope = scope.clone();
        runtime.hook_parsed(
            owner,
            dispatch,
            name,
            version,
            HookOptions::default(),
            move |_, fields, _, _| {
                let mut state = scope.state.lock().unwrap();
                state.location = fields
                    .get("loc")
                    .map(toolbox_plugin::game_model::value)
                    .unwrap_or(Value::Null);
                state.direction = fields
                    .get("w")
                    .map(toolbox_plugin::game_model::value)
                    .unwrap_or(json!(0));
                ParsedHookOutcome::Pass
            },
        )?;
    }
    let source = scope.clone();
    runtime.hook_parsed(
        owner,
        dispatch,
        "S_PLAYER_STAT_UPDATE",
        if major >= 93 {
            14
        } else {
            13
        },
        HookOptions::default(),
        move |dispatch, fields, _, _| {
            let values = toolbox_plugin::game_model::packet(fields);
            if yes(&source.state.lock().unwrap().config, "enabled") {
                let percent = |current: &str, max: &str| {
                    let current = values
                        .get(current)
                        .map(toolbox_plugin::js_number::number)
                        .unwrap_or(f64::NAN);
                    let max = values
                        .get(max)
                        .map(toolbox_plugin::js_number::number)
                        .unwrap_or(f64::NAN);
                    (current / max * 100.0 + 0.5).floor()
                };
                if let Err(error) = source
                    .use_potions(dispatch, true, percent("hp", "maxHp"))
                    .and_then(|_| source.use_potions(dispatch, false, percent("mp", "maxMp")))
                {
                    source
                        .runtime
                        .record_error(format!("Auto Potion: {error:#}"));
                }
            }
            ParsedHookOutcome::Pass
        },
    )?;
    let source = scope.clone();
    runtime.hook_parsed(
        owner,
        dispatch,
        "S_ITEMLIST",
        if major >= 96 {
            4
        } else {
            3
        },
        HookOptions::default(),
        move |_, fields, _, _| {
            if fields
                .get("gameId")
                .map(toolbox_plugin::game_model::value)
                .and_then(|value| value.as_u64())
                .is_some_and(|id| source.model.me.is(id))
            {
                let mut state = source.state.lock().unwrap();
                let hp: Vec<_> = state.hp.iter().map(|(key, _)| key.clone()).collect();
                let mp: Vec<_> = state.mp.iter().map(|(key, _)| key.clone()).collect();
                for (index, key) in hp.iter().enumerate() {
                    state.hp[index].1["amount"] = json!(source
                        .model
                        .inventory
                        .total(
                            toolbox_plugin::game_model::Container::All,
                            &[toolbox_plugin::js_number::number_string(key) as u64]
                        )
                        .unwrap_or(0));
                }
                for (index, key) in mp.iter().enumerate() {
                    state.mp[index].1["amount"] = json!(source
                        .model
                        .inventory
                        .total(
                            toolbox_plugin::game_model::Container::All,
                            &[toolbox_plugin::js_number::number_string(key) as u64]
                        )
                        .unwrap_or(0));
                }
            }
            ParsedHookOutcome::Pass
        },
    )?;
    let source = scope.clone();
    runtime.hook_raw(
        owner,
        dispatch,
        "S_RETURN_TO_LOBBY",
        HookOptions::default(),
        move |_, _, _, _, _, _| {
            let mut state = source.state.lock().unwrap();
            for (_, value) in &mut state.hp {
                value["amount"] = json!(0);
            }
            for (_, value) in &mut state.mp {
                value["amount"] = json!(0);
            }
            if let Some(timer) = state.resurrect.take() {
                source.runtime.clone().cancel_timer(timer);
            }
            RawHookOutcome::Pass
        },
    )?;
    let source = scope.clone();
    runtime.on(owner, "game.me.resurrect", false, move |runtime, _, _| {
        let delay = {
            let mut state = source.state.lock().unwrap();
            if let Some(timer) = state.resurrect.take() {
                runtime.cancel_timer(timer);
            }
            toolbox_plugin::js_number::timeout(toolbox_plugin::js_number::number(&state.config["delayafterRes"]))
        };
        let weak = Arc::downgrade(&source);
        let timer = runtime.timer(&source.owner, delay, None, move |_, _, _| {
            if let Some(source) = weak.upgrade() {
                source.state.lock().unwrap().resurrect = None;
            }
            Ok(())
        })?;
        source.state.lock().unwrap().resurrect = Some(timer);
        Ok(())
    })?;
    let source = scope.clone();
    runtime.register_command(owner, &["autopot", "pot"], move |_, dispatch, args| {
        source.command(dispatch, args)?;
        Ok(Value::Null)
    })?;
    let polled = scope.clone();
    let bank = services.settings.clone();
    let last_rev = AtomicU64::new(bank.mod_config_revision("auto-pot"));
    let saved = scope.clone();
    let restored = scope.clone();
    Ok(Port {
        owner: owner.clone(),
        settings: None,
        save: false,
        cleanup: Some(Arc::new(move || {
            let _ = &scope;
        })),
        poll: Some(Arc::new(move |_| {
            let rev = bank.mod_config_revision("auto-pot");
            if last_rev.swap(rev, Ordering::AcqRel) != rev {
                let config = load(&polled.root.join("config.json"), config_default())?;
                polled.state.lock().unwrap().config = config;
                polled.reload_list(true)?;
                polled.reload_list(false)?;
            }
            Ok(())
        })),
        save_state: Some(Arc::new(move || {
            let state = saved.state.lock().unwrap();
            let amounts = |entries: &[(String, Value)]| -> serde_json::Map<String, Value> {
                entries
                    .iter()
                    .map(|(k, v)| (k.clone(), json!({"amount": v["amount"], "inCd": v["inCd"]})))
                    .collect()
            };
            json!({
                "location": state.location,
                "direction": state.direction,
                "hp": amounts(&state.hp),
                "mp": amounts(&state.mp),
            })
        })),
        restore_state: Some(Arc::new(move |value| {
            let mut state = restored.state.lock().unwrap();
            if !value["location"].is_null() {
                state.location = value["location"].clone();
            }
            if !value["direction"].is_null() {
                state.direction = value["direction"].clone();
            }
            if let Some(hp) = value["hp"].as_object() {
                for (k, entry) in &mut state.hp {
                    if let Some(saved_entry) = hp.get(k) {
                        if !saved_entry["amount"].is_null() {
                            entry["amount"] = saved_entry["amount"].clone();
                        }
                        if !saved_entry["inCd"].is_null() {
                            entry["inCd"] = saved_entry["inCd"].clone();
                        }
                    }
                }
            }
            if let Some(mp) = value["mp"].as_object() {
                for (k, entry) in &mut state.mp {
                    if let Some(saved_entry) = mp.get(k) {
                        if !saved_entry["amount"].is_null() {
                            entry["amount"] = saved_entry["amount"].clone();
                        }
                        if !saved_entry["inCd"].is_null() {
                            entry["inCd"] = saved_entry["inCd"].clone();
                        }
                    }
                }
            }
        })),
    })
}
impl AutoPot {
    /// Read a potion list again. Potions already in use keep their cooldown,
    /// and new ones are counted now instead of when the bag is next opened.
    fn reload_list(&self, hp: bool) -> Result<()> {
        let mut values = sorted(load(&self.root.join(list_file(hp)), list_default(hp))?)?;
        let mut state = self.state.lock().unwrap();
        let old = if hp { &mut state.hp } else { &mut state.mp };
        for (key, potion) in &mut values {
            let amount = self.model.inventory.total(
                toolbox_plugin::game_model::Container::All,
                &[toolbox_plugin::js_number::number_string(key) as u64],
            );
            if let Some((_, before)) = old.iter().find(|(id, _)| id == key) {
                potion["amount"] = before["amount"].clone();
                potion["inCd"] = before["inCd"].clone();
            }
            if let Ok(amount) = amount {
                potion["amount"] = json!(amount);
            }
        }
        *old = values;
        Ok(())
    }
    /// Keep switches flipped in chat, so the settings page shows the same.
    fn save_switches(&self, keys: &[&str]) -> Result<()> {
        let path = self.root.join("config.json");
        let mut saved = load(&path, config_default())?;
        let state = self.state.lock().unwrap();
        for key in keys {
            saved[*key] = state.config[*key].clone();
        }
        drop(state);
        toolbox_plugin::desktop::write_json(&path, &saved)
    }
    fn message(&self, dispatch: &mut Dispatch, message: &str) -> Result<()> {
        self.chat.message(dispatch, Some(&self.prefix), message)
    }
    fn use_potions(
        self: &Arc<Self>,
        dispatch: &mut Dispatch,
        hp: bool,
        percent: f64,
    ) -> Result<()> {
        let game = self.game.snapshot();
        let me = self.model.me.snapshot();
        if game.state != toolbox_plugin::game::State::Ingame
            || game.loading
            || me["alive"] != true
            || self.model.me.mounted()
        {
            return Ok(());
        }
        let (config, resurrect, values) = {
            let state = self.state.lock().unwrap();
            (
                state.config.clone(),
                state.resurrect.is_some(),
                if hp {
                    state.hp.clone()
                } else {
                    state.mp.clone()
                },
            )
        };
        if resurrect || !yes(&config, if hp { "hp" } else { "mp" }) {
            return Ok(());
        }
        for (key, potion) in &values {
            let amount = toolbox_plugin::js_number::number(&potion["amount"]);
            let battle = if yes(potion, "inBattleground") {
                self.model.me.in_battleground() || me["zone"] == 152
            } else {
                !self.model.me.in_battleground()
            };
            let in_combat = !yes(potion, "inCombat") || self.model.me.in_combat();
            let threshold = if hp && yes(&config, "slaying") {
                percent <= toolbox_plugin::js_number::number(&potion["slay_at"]) && self.model.me.in_combat()
            } else {
                percent <= toolbox_plugin::js_number::number(&potion["use_at"]) && in_combat
            };
            if !yes(potion, "inCd") && amount > 0.0 && threshold && battle {
                let (location, direction) = {
                    let state = self.state.lock().unwrap();
                    (state.location.clone(), state.direction.clone())
                };
                packet::send(
                    dispatch,
                    "C_USE_ITEM",
                    3,
                    json!({"gameId":me["gameId"],"id":toolbox_plugin::js_number::number_string(key),"dbid":0,"target":0,"amount":1,"dest":{"x":0,"y":0,"z":0},"loc":location,"w":direction,"unk1":0,"unk2":0,"unk3":0,"unk4":true}),
                )?;
                {
                    let mut state = self.state.lock().unwrap();
                    let values = if hp { &mut state.hp } else { &mut state.mp };
                    if let Some((_, potion)) = values.iter_mut().find(|(id, _)| id == key) {
                        potion["inCd"] = json!(true);
                        potion["amount"] = json!(amount - 1.0);
                    }
                }
                let weak = Arc::downgrade(self);
                let used = key.clone();
                self.runtime.clone().timer(
                    &self.owner,
                    toolbox_plugin::js_number::timeout(toolbox_plugin::js_number::number(&potion["cd"]) * 1000.0),
                    None,
                    move |_, _, _| {
                        if let Some(source) = weak.upgrade() {
                            let mut state = source.state.lock().unwrap();
                            let values = if hp { &mut state.hp } else { &mut state.mp };
                            if let Some((_, potion)) = values.iter_mut().find(|(id, _)| *id == used) {
                                potion["inCd"] = json!(false);
                            }
                        }
                        Ok(())
                    },
                )?;
                if yes(&config, "notice") {
                    self.message(
                        dispatch,
                        &format!(
                            "Used {}, {} left.",
                            potion["name"].as_str().unwrap_or("undefined"),
                            comma(amount - 1.0)
                        ),
                    )?;
                }
            }
        }
        Ok(())
    }
    fn command(&self, dispatch: &mut Dispatch, args: &[String]) -> Result<()> {
        let first = args
            .first()
            .map(|value| value.to_lowercase())
            .unwrap_or_default();
        let second = args
            .get(1)
            .map(|value| value.to_lowercase())
            .unwrap_or_default();
        let message = match first.as_str() {
            "id" | "getid" | "itemid" => {
                match linked_item(&second) {
                    Some(id) => format!("Item number: {id}. Type it in the AutoPOT settings page."),
                    None => "No item found. Type \"pot id\" and a space, then Shift + left-click the item and press Enter.".into(),
                }
            }
            "notice" | "mp" | "mana" => {
                let key = if first == "notice" { "notice" } else { "mp" };
                let enabled = {
                    let mut state = self.state.lock().unwrap();
                    let enabled = !yes(&state.config, key);
                    state.config[key] = json!(enabled);
                    enabled
                };
                self.save_switches(&[key])?;
                format!(
                    "{} has {}.",
                    if key == "notice" { "Notice" } else { "MP pot" },
                    if enabled { "Enable" } else { "Disable" }
                )
            }
            "slay" | "slaying" => {
                let mut state = self.state.lock().unwrap();
                let enabled = !yes(&state.config, "slaying");
                let hp = yes(&state.config, "hp");
                state.config["slaying"] = json!(enabled);
                if !hp {
                    state.config["hp"] = json!(true);
                }
                drop(state);
                self.save_switches(&["slaying", "hp"])?;
                format!(
                    "Slaying mode has {}. {}",
                    if enabled { "Enable" } else { "Disable" },
                    if hp { "" } else { "HP pot has Enable." }
                )
            }
            "hp" => {
                let mut state = self.state.lock().unwrap();
                let enabled = !yes(&state.config, "hp");
                let slaying = yes(&state.config, "slaying");
                state.config["hp"] = json!(enabled);
                if slaying {
                    state.config["slaying"] = json!(false);
                }
                drop(state);
                self.save_switches(&["slaying", "hp"])?;
                format!(
                    "HP pot has {}. {}",
                    if enabled { "Enable" } else { "Disable" },
                    if slaying {
                        "Slaying mode has Disable."
                    } else {
                        ""
                    }
                )
            }
            "re" | "load" | "reload" => match second.as_str() {
                "hp" => {
                    self.reload_list(true)?;
                    "HP.json has been reloaded.".into()
                }
                "mp" => {
                    self.reload_list(false)?;
                    "MP.json has been reloaded.".into()
                }
                "config" => {
                    let values = load(&self.root.join("config.json"), config_default())?;
                    self.state.lock().unwrap().config = values;
                    "Config.json has been reloaded.".into()
                }
                _ => return Ok(()),
            },
            "info" | "option" | "status" | "debug" | "check" => return self.gui(dispatch, true),
            _ => return self.gui(dispatch, false),
        };
        self.message(dispatch, &message)
    }
    fn gui(&self, dispatch: &mut Dispatch, debug: bool) -> Result<()> {
        fn color(enabled: bool) -> &'static str {
            if enabled {
                "#4DE19C"
            } else {
                "#FE6F5E"
            }
        }
        fn flag(name: &str, enabled: bool) -> String {
            format!("<font color=\"#4DD0E1\" size=\"+20\">{name}: </font><font color=\"{}\" size=\"+20\">{}</font><br>",color(enabled),if enabled{"True"}else{"False"})
        }
        let (config, hp, mp) = {
            let state = self.state.lock().unwrap();
            (state.config.clone(), state.hp.clone(), state.mp.clone())
        };
        let mut parts =
            vec!["<font color=\"#4DD0E1\" size=\"+24\">===== Option =====</font><br>".to_owned()];
        if debug {
            for (name, key) in [
                ("Module", "enabled"),
                ("HP", "hp"),
                ("MP", "mp"),
                ("Slaying", "slaying"),
                ("Notice", "notice"),
            ] {
                parts.push(flag(name, yes(&config, key)));
            }
            parts.push(format!("<font color=\"#4DD0E1\" size=\"+20\">Delay After Resurrect: </font> <font color=\"#4DE19C\" size=\"+20\">{}</font>",config["delayafterRes"]));
            parts.push(
                "<br><font color=\"#4DD0E1\" size=\"+24\">===== Status =====</font><br>".into(),
            );
            let game = self.game.snapshot();
            let me = self.model.me.snapshot();
            for (name, enabled) in [
                ("Game", game.state == toolbox_plugin::game::State::Ingame),
                ("Loading", game.loading),
                ("Alive", me["alive"] == true),
                ("Mount", self.model.me.mounted()),
                ("Combat", self.model.me.in_combat()),
                ("Contract", self.model.contract.active()),
                ("Battleground", self.model.me.in_battleground()),
                ("Civil Unrest", me["zone"] == 152),
            ] {
                parts.push(flag(name, enabled));
            }
        } else {
            for (name, key, command) in [
                ("HP", "hp", "hp"),
                ("MP", "mp", "mp"),
                ("Slaying Mode", "slaying", "slay"),
                ("Notice", "notice", "notice"),
            ] {
                parts.push(format!("<a href=\"admincommand:/@autopot {command};autopot\"><font color=\"{}\" size=\"+20\">- {name}</font><br></a>",color(yes(&config,key))));
            }
            parts.push(
                "<br><font color=\"#4DD0E1\" size=\"+24\">===== Reload JSON ======</font><br>"
                    .into(),
            );
            for (name, key) in [
                ("Config.json", "config"),
                ("HP.json", "hp"),
                ("MP.json", "mp"),
            ] {
                parts.push(format!("<a href=\"admincommand:/@autopot reload {key}\"><font color=\"#FE6F5E\" size=\"+20\">- {name}</font><br></a>"));
            }
        }
        for (name, values) in [("HP", hp), ("MP", mp)] {
            parts.push(format!(
                "<br><font color=\"#4DD0E1\" size=\"+24\">===== {name} Potion =====</font><br>"
            ));
            for (index, (_, potion)) in values.iter().enumerate() {
                let amount = toolbox_plugin::js_number::number(&potion["amount"]);
                if amount > 0.0 {
                    parts.push(format!(
                        "<font color=\"#4DD0E1\" size=\"+20\">[{}] {} - {}</font><br>",
                        index + 1,
                        potion["name"].as_str().unwrap_or("undefined"),
                        comma(amount)
                    ));
                }
            }
        }
        let mut body = String::new();
        for part in parts {
            if body.encode_utf16().count() >= 16000 {
                body.push_str("Gui data limit exceeded, some values may be missing.");
                break;
            }
            body.push_str(&part);
        }
        packet::send(
            dispatch,
            "S_ANNOUNCE_UPDATE_NOTIFICATION",
            1,
            json!({"id":0,"title":if debug{"<font color=\"#E0B0FF\">Auto Potion - Debug</font>"}else{"<font color=\"#E0B0FF\">Auto Potion</font>"},"body":body}),
        )?;
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use toolbox_plugin::commands::{parse_args, strip_outer_html};

    #[test]
    fn item_links_typed_in_chat_give_the_item_number() {
        let line = "<FONT>pot id <ChatLinkAction param=\"1#6552@123456@Me\">&lt;Prime Recovery Potable&gt;</ChatLinkAction></FONT>";
        let args = parse_args(&strip_outer_html(line)).unwrap();
        assert_eq!(args[..2], ["pot", "id"]);
        assert_eq!(linked_item(&args[2].to_lowercase()), Some(6552));
        for text in ["", "6552", "#6552", "#@", "#0@", "#99999999999@"] {
            assert_eq!(linked_item(text), None, "{text}");
        }
    }
}
