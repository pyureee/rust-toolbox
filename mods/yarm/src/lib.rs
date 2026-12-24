//! YARM: change characters from a list, with a click or a command.
use anyhow::{Context, Result};
use serde_json::{json, Value};
use std::{
    path::Path,
    sync::{Arc, Mutex},
};
use toolbox_plugin::{
    chat::Chat,
    packet,
    ports::{Millis, Port, Services},
    runtime::{Owner, Runtime},
    Dispatch, HookFilter, HookOptions, ParsedHookOutcome,
};

const ID: &str = "yarm";

const COLORS: &[&str] = &[
    "#ffb3b3", "#ffc6b3", "#ffd9b3", "#ffecb3", "#ffffb3", "#ecffb3", "#d9ffb3", "#c6ffb3",
    "#b3ffb3", "#b3ffc6", "#b3ffd9", "#b3ffec", "#b3ffff", "#b3ecff", "#b3d9ff", "#b3c6ff",
    "#b3b3ff", "#c6b3ff", "#d9b3ff", "#ecb3ff", "#ffb3ff", "#ffb3ec", "#ffb3d9", "#ffb3c6",
];
const CLASSES: &[&str] = &[
    "Warrior",
    "Lancer",
    "Slayer",
    "Berserker",
    "Sorcerer",
    "Archer",
    "Priest",
    "Mystic",
    "Reaper",
    "Gunner",
    "Brawler",
    "Ninja",
    "Valkyrie",
];
struct State {
    base: u64,
    index: i64,
    characters: Vec<Option<Value>>,
}
struct Relog {
    state: Mutex<State>,
    runtime: Runtime,
    owner: Owner,
    chat: Arc<Chat>,
    model: Arc<toolbox_plugin::game_model::Model>,
    prefix: String,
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
    let source = Arc::new(Relog {
        state: Mutex::new(State {
            base: 54169999,
            index: -1,
            characters: vec![],
        }),
        runtime: runtime.clone(),
        owner: owner.clone(),
        chat,
        model: services
            .model
            .clone()
            .context("YARM requires native game state")?,
        prefix: services.label(ID, "YARM"),
    });
    let engine = source.clone();
    runtime.register_command(owner, &["relog", "yarm"], move |_, dispatch, args| {
        engine.command(dispatch, args)?;
        Ok(Value::Null)
    })?;
    let engine = source.clone();
    let version = dispatch.latest_version("C_REQUEST_NONDB_ITEM_INFO")?;
    runtime.hook_parsed(
        owner,
        dispatch,
        "C_REQUEST_NONDB_ITEM_INFO",
        version,
        HookOptions::default(),
        move |_, event, _, _| {
            let value = event
                .get("item")
                .map(toolbox_plugin::game_model::value)
                .and_then(|value| value.as_u64());
            if let Some(value) = value.filter(|value| (54170000..=54170099).contains(value)) {
                engine.state.lock().unwrap().base = 54169999;
                let engine = engine.clone();
    
                let _ = engine.runtime.clone().timer(
                    &engine.owner,
                    0,
                    None,
                    move |runtime, dispatch, _| {
                        runtime
                            .execute(dispatch, &["relog".into(), (value - 54169999).to_string()])?;
                        Ok(())
                    },
                );
                ParsedHookOutcome::Silenced
            } else {
                ParsedHookOutcome::Pass
            }
        },
    )?;
    let engine = source.clone();
    let version = if dispatch.major_patch_version() >= 95 { 18 } else { 17 };
    runtime.hook_parsed(owner,dispatch,"S_GET_USER_LIST",version,HookOptions::default(),move|_,event,_,_|{let value=toolbox_plugin::game_model::packet(event);let mut state=engine.state.lock().unwrap();if let Some(characters)=value.get("characters").and_then(Value::as_array){for character in characters{let position=character["position"].as_u64().unwrap_or(0);if position==0{continue;}let index=position as usize-1;if state.characters.len()<=index{state.characters.resize(index+1,None);}state.characters[index]=Some(json!({"id":character["id"],"name":character["name"],"class":character["class"]}));}}ParsedHookOutcome::Pass})?;
    let engine = source.clone();
    runtime.hook_parsed(
        owner,
        dispatch,
        "C_SELECT_USER",
        1,
        HookOptions {
            order: 100.0,
            filter: HookFilter {
                fake: None,
                ..Default::default()
            },
            once: false,
        },
        move |_, event, _, _| {
            let id = event.get("id").map(toolbox_plugin::game_model::value);
            let mut state = engine.state.lock().unwrap();
            state.index = state
                .characters
                .iter()
                .position(|character| {
                    character
                        .as_ref()
                        .is_some_and(|character| Some(&character["id"]) == id.as_ref())
                })
                .map(|index| index as i64)
                .unwrap_or(-1);
            ParsedHookOutcome::Pass
        },
    )?;
    let saved = source.clone();
    let restored = source.clone();
    Ok(Port {
        cleanup: Some(Arc::new(move || {
            let _ = &source;
        })),
        save_state: Some(Arc::new(move || {
            let state = saved.state.lock().unwrap();
            json!({
                "base": state.base,
                "index": state.index,
                "characters": state.characters,
            })
        })),
        restore_state: Some(Arc::new(move |value| {
            let mut state = restored.state.lock().unwrap();
            if let Some(base) = value["base"].as_u64() {
                state.base = base;
            }
            if let Some(index) = value["index"].as_i64() {
                state.index = index;
            }
            if let Some(chars) = value["characters"].as_array() {
                state.characters = chars
                    .iter()
                    .map(|v| (!v.is_null()).then(|| v.clone()))
                    .collect();
            }
        })),
        ..Port::new(owner)
    })
}
impl Relog {
    fn message(&self, dispatch: &mut Dispatch, message: &str) -> Result<()> {
        self.chat.message(dispatch, Some(&self.prefix), message)
    }
    fn command(self: &Arc<Self>, dispatch: &mut Dispatch, args: &[String]) -> Result<()> {
        let me = self.model.me.snapshot();
        if me["alive"] != true {
            self.message(
                dispatch,
                "<font color=\"#ff8080\">You cannot YARM while dead.</font>",
            )?;
        }
        if self.model.me.in_combat() {
            self.message(
                dispatch,
                "<font color=\"#ff8080\">You cannot YARM while in combat.</font>",
            )?;
        }
        let Some(arg) = args.first().filter(|arg| !arg.is_empty()) else {
            return self.print(dispatch);
        };
        if ["nx", "+", "++", "pv", "-", "--"].contains(&arg.as_str()) {
            let mut state = self.state.lock().unwrap();
            state.index += if ["nx", "+", "++"].contains(&arg.as_str()) {
                1
            } else {
                -1
            };
            if state.index < 0
                || state
                    .characters
                    .get(state.index as usize)
                    .is_none_or(Option::is_none)
            {
                state.index = 0;
            }
            drop(state);
            self.relog(dispatch)?;
            return self.relog(dispatch);
        }
        let number = toolbox_plugin::js_number::parse_int(arg, None);
        if !number.is_nan() {
            let mut state = self.state.lock().unwrap();
            if number > state.characters.len() as f64 {
                drop(state);
                return self.message(dispatch,&format!("<font color=\"#ff8080\">Not enough characters to populate your argument {}.</font>",toolbox_plugin::js_number::display(number)));
            }
            state.index = number as i64 - 1;
            drop(state);
            self.relog(dispatch)
        } else {
            let mut state = self.state.lock().unwrap();
            if let Some(index) = state.characters.iter().position(|character| {
                character
                    .as_ref()
                    .and_then(|character| character["name"].as_str())
                    .is_some_and(|name| name.to_lowercase() == arg.to_lowercase())
            }) {
                state.index = index as i64;
                drop(state);
                self.relog(dispatch)
            } else {
                drop(state);
                self.pane(dispatch)?;
                self.message(dispatch,&format!("<font color=\"#ff8080\">The character you provided (<font color=\"#ffbf80\">{arg}</font>) does not exist.</font>"))
            }
        }
    }
    fn relog(self: &Arc<Self>, dispatch: &mut Dispatch) -> Result<()> {
        let id = {
            let state = self.state.lock().unwrap();
            state
                .characters
                .get(usize::try_from(state.index).unwrap_or(usize::MAX))
                .and_then(Option::as_ref)
                .context("Character index is unavailable")?["id"]
                .clone()
        };
        packet::send(dispatch, "C_RETURN_TO_LOBBY", 1, json!({}))?;
        let engine = self.clone();
        let hooks = Arc::new(Mutex::new(Vec::<u64>::new()));
        let pending = hooks.clone();
        let prepare = self.runtime.clone().hook_parsed(
            &self.owner,
            dispatch,
            "S_PREPARE_RETURN_TO_LOBBY",
            1,
            HookOptions {
                once: true,
                ..Default::default()
            },
            move |dispatch, _, _, _| {
                let _ = packet::send(dispatch, "S_RETURN_TO_LOBBY", 1, json!({}));
                let queued = pending.clone();
                let id = id.clone();
                let owned = engine.owner.clone();
                let runtime = engine.runtime.clone();
                if let Ok(lobby) = engine.runtime.clone().hook_parsed(
                    &engine.owner,
                    dispatch,
                    "S_RETURN_TO_LOBBY",
                    1,
                    HookOptions {
                        once: true,
                        ..Default::default()
                    },
                    move |_, _, _, _| {
                        let id = id.clone();
                        let _ = runtime
                            .clone()
                            .timer(&owned, 0, None, move |_, dispatch, _| {
                                packet::send(
                                    dispatch,
                                    "C_SELECT_USER",
                                    1,
                                    json!({"id":id,"unk":0}),
                                )?;
                                Ok(())
                            });
                        ParsedHookOutcome::Pass
                    },
                ) {
                    queued.lock().unwrap().push(lobby);
                }
                ParsedHookOutcome::Pass
            },
        )?;
        hooks.lock().unwrap().push(prepare);
        self.runtime
            .clone()
            .timer(&self.owner, 16000, None, move |_, dispatch, _| {
                for hook in hooks.lock().unwrap().iter() {
                    dispatch.unhook(*hook);
                }
                Ok(())
            })?;
        Ok(())
    }
    fn print(&self, dispatch: &mut Dispatch) -> Result<()> {
        let characters = {
            let mut state = self.state.lock().unwrap();
            state.base = 54169999;
            state.characters.clone()
        };
        let mut base = 54169999;
        for (index, character) in characters.iter().enumerate() {
            if let Some(character) = character {
                base += 1;
                let name = character["name"].as_str().unwrap_or("undefined");
                let class = character["class"]
                    .as_u64()
                    .and_then(|index| CLASSES.get(index as usize))
                    .copied()
                    .unwrap_or("undefined");
                let color = COLORS.get(index).copied().unwrap_or("undefined");
                self.chat.message(dispatch,None,&format!("<font color=\"{color}\"><ChatLinkAction param=\"1#####{base}@-1@Hail\">[Relog]</ChatLinkAction></font> <font color=\"#9f80ff\">{}</font><font color=\"#999999\"> : </font><font color=\"#bf80ff\">{name}</font> <font color=\"#df80ff\"><font color=\"#999999\">(</font>{class}<font color=\"#999999\">)</font></font>",index+1))?;
            }
        }
        Ok(())
    }
    fn pane(&self, dispatch: &mut Dispatch) -> Result<()> {
        self.message(dispatch,"<font color=\"#999999\">{</font> <font color=\"#9f80ff\">Yet Another Relog Mod <font color=\"#999999\">==></font> Command Pane</font> <font color=\"#999999\">}</font>\n<font color=\"#9f80ff\">relog</font> <font color=\"#bf80ff\">(name)</font> <font color=\"#999999\">:</font> <font color=\"#ffffff\">Relogs to the character with your given name.</font>\n<font color=\"#9f80ff\">relog</font> <font color=\"#bf80ff\">[nx <font color=\"#999999\">||</font> + <font color=\"#999999\">||</font> f] </font><font color=\"#999999\">:</font> <font color=\"#ffffff\">Relogs you to the next character in your list.</font>\n<font color=\"#9f80ff\">relog</font> <font color=\"#bf80ff\">[pv <font color=\"#999999\">||</font> - <font color=\"#999999\">||</font> b] </font><font color=\"#999999\">:</font> <font color=\"#ffffff\">Relogs you to the previous character in your list.</font>")
    }
}
toolbox_plugin::export!("yarm", toolbox_plugin_yarm, install);
