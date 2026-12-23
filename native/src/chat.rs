//! Native command/chat service. No callback runs under a registry/state lock.
use crate::{
    commands::{parse_args, strip_outer_html},
    console::{Level, Line},
    runtime::{Owner, Runtime, Scope},
    settings::Settings,
};
use anyhow::{Context, Result};
use serde_json::Value;
use std::{
    collections::{BTreeMap, VecDeque},
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc, Mutex,
    },
};
use toolbox_core::{Dispatch, FieldValue, HookFilter, HookOptions, ParsedHookOutcome};
pub type Control = Arc<dyn Fn(&str, &str, &mut Dispatch) -> Result<bool> + Send + Sync>;
struct State {
    loaded: bool,
    queue: Option<Vec<(Option<String>, String)>>,
    last_error: Option<String>,
    last_channel_name: String,
    logs: VecDeque<LogEntry>,
    next_log: u64,
    delivered_log: u64,
}
struct LogEntry {
    sequence: u64,
    line: Line,
}
pub struct Chat {
    runtime: Runtime,
    pub owner: Owner,
    pub settings: Arc<Settings>,
    settings_rev_seen: AtomicU64,
    state: Mutex<State>,
    has_unread_console: AtomicBool,
    control: Mutex<Option<Control>>,
    windows: std::sync::OnceLock<std::sync::Weak<crate::settings::Bank>>,
    publisher: String,
    environment: String,
}
fn int(value: Option<&FieldValue>) -> Option<i64> {
    match value {
        Some(FieldValue::Int32(value)) => Some((*value).into()),
        Some(FieldValue::UInt32(value)) => Some((*value).into()),
        _ => None,
    }
}
fn text(value: Option<&FieldValue>) -> Option<&str> {
    match value {
        Some(FieldValue::String(value)) => Some(value),
        _ => None,
    }
}
fn public_command(message: &str) -> Option<&str> {
    let rest = message.strip_prefix('!')?;
    if rest.is_empty() || rest.starts_with('!') {
        return None;
    }
    let first = rest.chars().next()?;
    let tail = &rest[first.len_utf8()..];
    if tail
        .chars()
        .any(|c| matches!(c, '\n' | '\r' | '\u{2028}' | '\u{2029}'))
    {
        return None;
    }
    Some(rest)
}
impl Chat {
    pub fn install(
        runtime: &mut Runtime,
        dispatch: &mut Dispatch,
        settings: Arc<Settings>,
        publisher: &str,
        environment: &str,
    ) -> Result<Arc<Self>> {
        let owner = runtime.load("command", Scope::Network(1))?;
        let settings_rev_seen = AtomicU64::new(settings.revision());
        let initial_channel = settings.data_shared()["private_channel_name"]
            .as_str()
            .unwrap_or("")
            .to_owned();
        let chat = Arc::new(Self {
            runtime: runtime.clone(),
            owner: owner.clone(),
            settings,
            settings_rev_seen,
            state: Mutex::new(State {
                loaded: false,
                queue: Some(vec![]),
                last_error: None,
                last_channel_name: initial_channel,
                logs: VecDeque::new(),
                next_log: 0,
                delivered_log: 0,
            }),
            has_unread_console: AtomicBool::new(false),
            control: Mutex::new(None),
            windows: Default::default(),
            publisher: publisher.into(),
            environment: environment.into(),
        });
        let service = chat.clone();
        runtime.hook_event(
            &owner,
            dispatch,
            "S_LOGIN",
            HookOptions::default(),
            move |_, _| {
                service.state.lock().unwrap().loaded = false;
                None
            },
        )?;
        let service = chat.clone();
        let handle = runtime.clone();
        runtime.hook_event(
            &owner,
            dispatch,
            "S_SPAWN_ME",
            HookOptions::default(),
            move |_, _| {
                {
                    let mut state = service.state.lock().unwrap();
                    if state.loaded {
                        return None;
                    }
                    state.loaded = true;
                }
                let weak = Arc::downgrade(&service);
                let mut scheduler = handle.clone();
                let owner = service.owner.clone();
                // nextTick runs after the current received batch, before its next I/O.
                let _ = scheduler.timer(&owner, 0, None, move |runtime, dispatch, _| {
                    let Some(service) = weak.upgrade() else {
                        return Ok(());
                    };
                    let channel_name = service.settings.data_shared()["private_channel_name"]
                        .as_str()
                        .unwrap_or("")
                        .to_owned();
                    service.state.lock().unwrap().last_channel_name = channel_name.clone();
                    dispatch.write_message(
                        false,
                        "S_JOIN_PRIVATE_CHANNEL",
                        Some(2),
                        &BTreeMap::from([
                            ("index".into(), FieldValue::Int32(7)),
                            ("channelId".into(), FieldValue::Int32(-2)),
                            ("unk".into(), FieldValue::Array(vec![])),
                            ("name".into(), FieldValue::String(channel_name)),
                        ]),
                    )?;
                    if service.settings.enabled("login_message") {
                        let environment = if service.environment == "live" {
                            String::new()
                        } else {
                            format!("{} ", service.environment)
                        };
                        service.message(
                            dispatch,
                            None,
                            &format!(
                                "{}-{}.{} {environment}({})",
                                service.publisher.to_uppercase(),
                                dispatch.major_patch_version,
                                dispatch.minor_patch_version,
                                dispatch.protocol_version
                            ),
                        )?;
                    }
                    let weak = Arc::downgrade(&service);
                    let owner = service.owner.clone();
                    runtime.timer(&owner, 2000, None, move |_, dispatch, _| {
                        let Some(service) = weak.upgrade() else {
                            return Ok(());
                        };
                        let queued = service.state.lock().unwrap().queue.take();
                        if let Some(queued) = queued {
                            for (module, message) in queued {
                                service.message(dispatch, module.as_deref(), &message)?;
                            }
                        }
                        Ok(())
                    })?;
                    Ok(())
                });
                None
            },
        )?;
        for (name, field, value, version) in [
            ("S_JOIN_PRIVATE_CHANNEL", "index", 7, 2),
            ("C_LEAVE_PRIVATE_CHANNEL", "index", 7, 1),
        ] {
            runtime.hook_parsed(
                &owner,
                dispatch,
                name,
                version,
                HookOptions::default(),
                move |_, event, _, _| {
                    if int(event.get(field)) == Some(value) {
                        ParsedHookOutcome::Silenced
                    } else {
                        ParsedHookOutcome::Pass
                    }
                },
            )?;
        }
        if dispatch.major_patch_version >= 35 {
            runtime.hook_parsed(
                &owner,
                dispatch,
                "C_REQUEST_PRIVATE_CHANNEL_INFO",
                2,
                HookOptions::default(),
                |dispatch, event, _, _| {
                    if int(event.get("channelId")) != Some(-2) {
                        return ParsedHookOutcome::Pass;
                    }
                    let _ = dispatch.write_message(
                        false,
                        "S_REQUEST_PRIVATE_CHANNEL_INFO",
                        Some(2),
                        &BTreeMap::from([
                            ("owner".into(), FieldValue::Bool(true)),
                            ("password".into(), FieldValue::UInt16(0)),
                            ("members".into(), FieldValue::Array(vec![])),
                            ("friends".into(), FieldValue::Array(vec![])),
                        ]),
                    );
                    ParsedHookOutcome::Silenced
                },
            )?;
        }
        for name in ["C_CHAT", "C_WHISPER"] {
            let version = if name == "C_WHISPER" && dispatch.major_patch_version >= 108 {
                2
            } else {
                1
            };
            let service = chat.clone();
            runtime.hook_parsed(
                &owner,
                dispatch,
                name,
                version,
                HookOptions {
                    order: -10.0,
                    ..Default::default()
                },
                move |dispatch, event, _, _| {
                    let message = text(event.get("message")).unwrap_or("");
                    let stripped = strip_outer_html(message);
                    let input = if name == "C_CHAT" && int(event.get("channel")) == Some(18) {
                        Some(message)
                    } else if service.settings.enabled("public_enable") {
                        public_command(&stripped)
                    } else {
                        None
                    };
                    let Some(input) = input else {
                        return ParsedHookOutcome::Pass;
                    };
                    let error = service.input(dispatch, input);
                    let success = error.is_none();
                    service.state.lock().unwrap().last_error = error;
                    if success {
                        ParsedHookOutcome::Silenced
                    } else {
                        ParsedHookOutcome::Pass
                    }
                },
            )?;
            let service = chat.clone();
            runtime.hook_parsed(
                &owner,
                dispatch,
                name,
                version,
                HookOptions {
                    order: 10.0,
                    filter: HookFilter {
                        silenced: None,
                        ..Default::default()
                    },
                    once: false,
                },
                move |dispatch, _, _, metadata| {
                    if name == "C_WHISPER" && !service.settings.enabled("public_enable") {
                        return ParsedHookOutcome::Pass;
                    }
                    let error = service.state.lock().unwrap().last_error.take();
                    if let Some(error) = error {
                        if !metadata.silenced {
                            let _ = service.message(dispatch, None, &error);
                        }
                        ParsedHookOutcome::Silenced
                    } else {
                        ParsedHookOutcome::Pass
                    }
                },
            )?;
        }
        let weak = Arc::downgrade(&chat);
        runtime.register_command(&owner, &["toolbox", "proxy"], move |_, dispatch, args| {
            let service = weak.upgrade().context("Command service unloaded")?;
            service.toolbox(dispatch, args)?;
            Ok(Value::Null)
        })?;
        Ok(chat)
    }
    /// Loads, unloads or reloads a mod of this connection.
    pub(crate) fn control(&self, action: &str, name: &str, dispatch: &mut Dispatch) -> Result<bool> {
        let control = self.control.lock().unwrap().clone();
        control.map_or(Ok(false), |control| control(action, name, dispatch))
    }
    pub fn set_control(&self, control: Control) {
        *self.control.lock().unwrap() = Some(control);
    }
    pub(crate) fn sync_settings(&self, dispatch: &mut Dispatch) {
        let rev = self.settings.revision();
        if self.settings_rev_seen.load(Ordering::Acquire) == rev {
            return;
        }
        self.settings_rev_seen.store(rev, Ordering::Release);
        let channel_name = self.settings.data_shared()["private_channel_name"]
            .as_str()
            .unwrap_or("")
            .to_owned();
        let should_rejoin = {
            let mut state = self.state.lock().unwrap();
            if state.loaded && state.last_channel_name != channel_name {
                state.last_channel_name = channel_name.clone();
                true
            } else {
                false
            }
        };
        if should_rejoin {
            if let Err(error) = dispatch.write_message(
                false,
                "S_JOIN_PRIVATE_CHANNEL",
                Some(2),
                &BTreeMap::from([
                    ("index".into(), FieldValue::Int32(7)),
                    ("channelId".into(), FieldValue::Int32(-2)),
                    ("unk".into(), FieldValue::Array(vec![])),
                    ("name".into(), FieldValue::String(channel_name)),
                ]),
            ) {
                self.log(&format!("Failed to update Toolbox private channel name: {error:#}"));
            }
        }
    }
    pub fn set_windows(&self, bank: &Arc<crate::settings::Bank>) {
        let _ = self.windows.set(Arc::downgrade(bank));
    }
    /// Runs a typed command. `None` means there is no such command.
    pub(crate) fn execute(&self, dispatch: &mut Dispatch, args: &[String]) -> Result<Option<Value>> {
        let bank = self.windows.get().and_then(std::sync::Weak::upgrade);
        if bank.is_some_and(|bank| crate::mod_windows::run(&bank, args)) {
            return Ok(Some(Value::Null));
        }
        self.runtime.clone().execute(dispatch, args)
    }
    fn input(&self, dispatch: &mut Dispatch, line: &str) -> Option<String> {
        let args = match parse_args(&strip_outer_html(line)) {
            Ok(args) => args,
            Err(error) => return Some(format!("Syntax error: {error}")),
        };
        let name = args.first().map(String::as_str).unwrap_or("undefined");
        match self.execute(dispatch, &args) {
            Ok(Some(_)) => None,
            Ok(None) => Some(format!("Unknown command \"{name}\"")),
            Err(error) => {
                let _ = self.message(
                    dispatch,
                    None,
                    &format!("Error running callback for command \"{name}\""),
                );
                self.log(&format!("{error:#}"));
                None
            }
        }
    }
    pub fn message(
        &self,
        dispatch: &mut Dispatch,
        module: Option<&str>,
        message: &str,
    ) -> Result<()> {
        {
            let mut state = self.state.lock().unwrap();
            if let Some(queue) = state.queue.as_mut() {
                anyhow::ensure!(queue.len() < 4096, "Command startup message queue is full");
                queue.push((module.map(str::to_owned), message.into()));
                return Ok(());
            }
        }
        let prefix = module.filter(|_| !self.settings.enabled("hide_module_names"));
        if self.settings.enabled("silent_mode") {
            self.log(
                &prefix
                    .map(|name| format!("[{name}] {message}"))
                    .unwrap_or_else(|| message.into()),
            );
            return Ok(());
        }
        let message = prefix
            .map(|name| format!("[{name}] {message}"))
            .unwrap_or_else(|| format!(" {message}"));
        dispatch.write_message(
            false,
            "S_PRIVATE_CHAT",
            Some(1),
            &BTreeMap::from([
                ("channel".into(), FieldValue::UInt32(0xffff_fffe)),
                ("authorID".into(), FieldValue::UInt64(0)),
                ("authorName".into(), FieldValue::String(String::new())),
                ("message".into(), FieldValue::String(message)),
            ]),
        )?;
        Ok(())
    }
    pub fn log(&self, message: &str) {
        self.log_with_level(Level::Info, message);
    }
    pub fn log_with_level(&self, level: Level, message: &str) {
        let mut state = self.state.lock().unwrap();
        if state.logs.len() == 512 {
            state.logs.pop_front();
        }
        state.next_log = state.next_log.saturating_add(1);
        let sequence = state.next_log;
        state.logs.push_back(LogEntry {
            sequence,
            line: Line {
                level,
                message: message.into(),
            },
        });
        self.has_unread_console.store(true, Ordering::Release);
    }
    #[inline]
    pub fn has_console_logs(&self) -> bool {
        self.has_unread_console.load(Ordering::Acquire)
    }
    pub fn logs(&self) -> Vec<String> {
        self.state
            .lock()
            .unwrap()
            .logs
            .iter()
            .map(|entry| entry.line.message.clone())
            .collect()
    }
    pub fn take_console_logs(&self) -> Vec<Line> {
        if !self.has_unread_console.load(Ordering::Acquire) {
            return Vec::new();
        }
        let mut state = self.state.lock().unwrap();
        let messages = state
            .logs
            .iter()
            .filter(|entry| entry.sequence > state.delivered_log)
            .map(|entry| entry.line.clone())
            .collect();
        state.delivered_log = state.next_log;
        self.has_unread_console.store(false, Ordering::Release);
        messages
    }
    fn toolbox(&self, dispatch: &mut Dispatch, args: &[String]) -> Result<()> {
        let sub = args
            .first()
            .map(|arg| arg.to_lowercase())
            .unwrap_or_default();
        let answer = match sub.as_str() {
            "silent" => {
                let enabled = self.settings.toggle("silent_mode", false)?;
                format!(
                    "Command messages in game chat will be {}",
                    if enabled { "hidden" } else { "visible" }
                )
            }
            "onlychannel" => {
                let enabled = self.settings.toggle("public_enable", false)?;
                format!(
                    "Commands can now be entered in {}",
                    if enabled {
                        "all chat channels"
                    } else {
                        "Toolbox channel only"
                    }
                )
            }
            "loginmessage" => {
                let enabled = self.settings.toggle("login_message", false)?;
                format!(
                    "Toolbox login message {}",
                    if enabled { "enabled" } else { "disabled" }
                )
            }
            "load" | "unload" | "reload" => {
                let Some(name) = args.get(1).filter(|name| !name.is_empty()) else {
                    return self.message(dispatch, None, "No module name specified!");
                };
                let mode = args.get(2).map(String::as_str).unwrap_or("0");
                let success = self.control(&sub, name, dispatch).unwrap_or_else(|error| {
                    self.log(&format!(
                        "Error running toolbox {sub} for \"{name}\": {error:#}"
                    ));
                    false
                });
                if sub == "reload" {
                    if success {
                        format!("Reloaded \"{name}\"!")
                    } else {
                        format!("Unable to reload \"{name}\", check log for details!")
                    }
                } else if mode == "0" {
                    format!(
                        "{} network instance for mod \"{name}\"{}",
                        if success {
                            if sub == "load" {
                                "Loaded"
                            } else {
                                "Unloaded"
                            }
                        } else {
                            if sub == "load" {
                                "Unable to load"
                            } else {
                                "Unable to unload"
                            }
                        },
                        if success {
                            " in current connection!"
                        } else {
                            "!"
                        }
                    )
                } else if success {
                    format!(
                        "{} \"{name}\"!",
                        if sub == "load" { "Loaded" } else { "Unloaded" }
                    )
                } else {
                    format!("Unable to {sub} \"{name}\", check log for details!")
                }
            }
            _ => {
                for message in ["TERA Toolbox commands:","silent - Toggles ability to hide command messages from game chat","onlychannel - Toggles ability to enter commands in Toolbox channel only (recommended) or all channels","loginmessage - Toggles the status message shown on login","load [module name] [0(default) - load network part, 1 - load fully] - Loads the given module","unload [module name] [0(default) - unload network part, 1 - unload fully] - Unloads the given module","reload [module name] - Reloads the given module"]{self.message(dispatch,None,message)?;}
                return Ok(());
            }
        };
        self.message(dispatch, None, &answer)
    }
    pub fn shutdown(&self) -> Result<()> {
        self.settings.save()
    }
}
