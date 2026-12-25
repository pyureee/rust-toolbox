//! PR's case-sensitive nested command registry, separate from global aliases.
use crate::{
    chat::Chat,
    runtime::{Owner, Runtime},
};
use anyhow::{Context, Result};
use indexmap::IndexMap;
use serde_json::Value;
use std::sync::{Arc, Mutex, OnceLock};
use toolbox_plugin::Dispatch;
pub type Callback = Arc<dyn Fn(&mut Dispatch, &[String]) -> Result<()> + Send + Sync>;
const HIDDEN: [&str; 6] = [
    "$default",
    "lancerblock",
    "zerkblock",
    "zerk ab",
    "lancer sb",
    "lancer entry",
];
pub struct Commands {
    callbacks: Mutex<IndexMap<String, Callback>>,
    chat: Arc<Chat>,
    prefix: String,
    runtime: Runtime,
    on_settings_change: OnceLock<Arc<dyn Fn(&mut Dispatch, bool, bool) -> Result<()> + Send + Sync>>,
}
impl Commands {
    pub fn install(
        runtime: &mut Runtime,
        owner: &Owner,
        dispatch: &mut Dispatch,
        chat: Arc<Chat>,
        prefix: &str,
    ) -> Result<Arc<Self>> {
        let commands = Arc::new(Self {
            callbacks: Mutex::new(IndexMap::new()),
            chat,
            prefix: prefix.into(),
            runtime: runtime.clone(),
            on_settings_change: OnceLock::new(),
        });
        let state = commands.clone();
        runtime.register_command(owner, &["pr"], move |_, dispatch, args| {
            state.execute(dispatch, args)?;
            Ok(Value::Null)
        })?;
        let _ = dispatch;
        Ok(commands)
    }
    /// Returns whether an existing registration was replaced. Callers retain
    /// the source's debug log for duplicates without invoking it under a lock.
    pub fn add(&self, name: &str, callback: Callback) -> bool {
        self.callbacks
            .lock()
            .unwrap()
            .insert(name.into(), callback)
            .is_some()
    }
    pub fn remove(&self, name: &str) {
        self.callbacks.lock().unwrap().shift_remove(name);
    }
    pub fn names(&self) -> Vec<String> {
        self.callbacks.lock().unwrap().keys().cloned().collect()
    }
    pub fn message(&self, dispatch: &mut Dispatch, message: &str) -> Result<()> {
        self.chat.message(dispatch, Some(&self.prefix), message)
    }
    pub fn log(&self, message: &str) {
        self.chat.log(message);
    }
    pub fn execute(&self, dispatch: &mut Dispatch, args: &[String]) -> Result<()> {
        let name = args
            .first()
            .filter(|name| !name.is_empty())
            .map(String::as_str)
            .unwrap_or("$default");
        let remaining = if args.is_empty() { &[][..] } else { &args[1..] };
        let nested = format!(
            "{name} {}",
            remaining.first().map(String::as_str).unwrap_or("undefined")
        );
        let (callback, skip) = {
            let callbacks = self.callbacks.lock().unwrap();
            if let Some(callback) = callbacks.get(&nested) {
                (Some(callback.clone()), 1)
            } else {
                (callbacks.get(name).cloned(), 0)
            }
        };
        if let Some(callback) = callback {
            return callback(dispatch, &remaining[skip.min(remaining.len())..]);
        }
        let names = self
            .names()
            .into_iter()
            .filter(|name| !HIDDEN.contains(&name.as_str()))
            .collect::<Vec<_>>()
            .join("/");
        self.message(dispatch, &format!("invalid command. {names}"))
    }
    pub fn exec(&self, dispatch: &mut Dispatch, args: &[String]) -> Result<Option<Value>> {
        self.runtime.clone().execute(dispatch, args)
    }
    pub fn bind_on_settings_change(
        &self,
        callback: Arc<dyn Fn(&mut Dispatch, bool, bool) -> Result<()> + Send + Sync>,
    ) {
        let _ = self.on_settings_change.set(callback);
    }
    pub fn settings(self: &Arc<Self>, settings: Arc<super::settings::FileSettings>) {
        for name in ["$default", "on", "off", "block", "delay", "jaunt"] {
            let commands = Arc::downgrade(self);
            let settings = settings.clone();
            self.add(
                name,
                Arc::new(move |dispatch, args| {
                    let commands = commands
                        .upgrade()
                        .context("Prediction commands are closed")?;
                    let was_enabled = settings.enabled();
                    let mut changed = false;
                    let mut answer = String::new();
                    settings.mutate(|info| match name {
                        "$default" => {
                            changed = true;
                            info["enabled"] =
                                Value::Bool(!crate::settings::truthy(&info["enabled"]));
                            answer = format!(
                                "PR has been turned {}",
                                if crate::settings::truthy(&info["enabled"]) {
                                    "on"
                                } else {
                                    "off"
                                }
                            );
                        }
                        "on" | "off" => {
                            changed = true;
                            info["enabled"] = Value::Bool(name == "on");
                            answer = format!("PR has been turned {name}");
                        }
                        "block" | "jaunt" => {
                            changed = true;
                            info[name] = Value::Bool(!crate::settings::truthy(&info[name]));
                            answer = format!(
                                "Smooth {} has been turned {}",
                                if name == "block" { "block" } else { "jaunt" },
                                if crate::settings::truthy(&info[name]) {
                                    "on"
                                } else {
                                    "off"
                                }
                            );
                        }
                        "delay" => {
                            let delay = args
                                .first()
                                .map(|value| crate::js_number::number_string(value))
                                .unwrap_or(f64::NAN);
                            if !delay.is_finite() || delay < 0. {
                                answer = "The artificial delay needs to be a number >= 0".into();
                            } else {
                                changed = true;
                                info["delay"] = serde_json::json!(delay);
                                answer = format!(
                                    "Set artificial delay to {}",
                                    crate::js_number::display(delay)
                                );
                            }
                        }
                        _ => unreachable!(),
                    });
                    if changed {
                        if let Err(error) = settings.save() {
                            commands.log(&format!("[PR] Could not save config.json: {error:#}"));
                        }
                        let now_enabled = settings.enabled();
                        if was_enabled != now_enabled {
                            if let Some(callback) = commands.on_settings_change.get() {
                                if let Err(error) = callback(dispatch, was_enabled, now_enabled) {
                                    commands.log(&format!(
                                        "[PR] Could not apply enabled transition: {error:#}"
                                    ));
                                }
                            }
                        }
                    }
                    commands.message(dispatch, &answer)
                }),
            );
        }
    }
}
