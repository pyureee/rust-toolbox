pub mod backend;
pub mod detect;
use crate::{
    chat::Chat,
    game_model::Model,
    ports::{Port, Services},
    runtime::{Owner, Runtime},
    settings::Settings,
};
use anyhow::{Context, Result};
use backend::{Backend, Completion, Request};
use detect::{normalize_na, sanitize, Detector};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, VecDeque},
    path::Path,
    sync::{Arc, Mutex},
};
use toolbox_core::{Dispatch, FieldValue, HookOptions, Name};
/// Every language with its name, as shown on the settings page.
pub const LANGUAGES: &[(&str, &str)] = &[
    ("af", "Afrikaans"), ("sq", "Albanian"), ("ar", "Arabic"), ("az", "Azerbaijani"),
    ("eu", "Basque"), ("be", "Belarusian"), ("bn", "Bengali"), ("bg", "Bulgarian"),
    ("ca", "Catalan"), ("zh-CN", "Chinese (Simplified)"), ("zh-TW", "Chinese (Traditional)"),
    ("hr", "Croatian"), ("cs", "Czech"), ("da", "Danish"), ("nl", "Dutch"), ("en", "English"),
    ("eo", "Esperanto"), ("et", "Estonian"), ("tl", "Filipino"), ("fi", "Finnish"),
    ("fr", "French"), ("gl", "Galician"), ("ka", "Georgian"), ("de", "German"), ("el", "Greek"),
    ("gu", "Gujarati"), ("ht", "Haitian Creole"), ("iw", "Hebrew"), ("hi", "Hindi"),
    ("hu", "Hungarian"), ("is", "Icelandic"), ("id", "Indonesian"), ("ga", "Irish"),
    ("it", "Italian"), ("ja", "Japanese"), ("kn", "Kannada"), ("ko", "Korean"), ("la", "Latin"),
    ("lv", "Latvian"), ("lt", "Lithuanian"), ("mk", "Macedonian"), ("ms", "Malay"),
    ("mt", "Maltese"), ("no", "Norwegian"), ("fa", "Persian"), ("pl", "Polish"),
    ("pt", "Portuguese"), ("ro", "Romanian"), ("ru", "Russian"), ("sr", "Serbian"),
    ("sk", "Slovak"), ("sl", "Slovenian"), ("es", "Spanish"), ("sw", "Swahili"),
    ("sv", "Swedish"), ("ta", "Tamil"), ("te", "Telugu"), ("th", "Thai"), ("tr", "Turkish"),
    ("uk", "Ukrainian"), ("ur", "Urdu"), ("vi", "Vietnamese"), ("cy", "Welsh"), ("yi", "Yiddish"),
];
/// The chat commands also accept "any", which is not a language of its own.
fn known(language: &str) -> bool {
    language == "any" || LANGUAGES.iter().any(|(code, _)| *code == language)
}
struct Job {
    name: String,
    version: u32,
    event: BTreeMap<Name, FieldValue>,
    text: String,
    outgoing: bool,
}
struct State {
    next: u64,
    pending: BTreeMap<u64, Job>,
    ready: VecDeque<Completion>,
    closed: bool,
}
struct Translator {
    state: Mutex<State>,
    settings: Arc<Settings>,
    detector: Detector,
    backend: Arc<dyn Backend>,
    model: Arc<Model>,
    chat: Arc<Chat>,
    prefix: String,
    publisher: String,
    owner: Owner,
}
fn text(value: Option<&Value>) -> String {
    match value {
        Some(Value::String(value)) => value.clone(),
        Some(value) => value.to_string(),
        None => "undefined".into(),
    }
}
impl Translator {
    fn message(&self, dispatch: &mut Dispatch, message: &str) -> Result<()> {
        self.chat.message(dispatch, Some(&self.prefix), message)
    }
    fn start(
        &self,
        name: &str,
        version: u32,
        event: &BTreeMap<Name, FieldValue>,
        outgoing: bool,
    ) -> Result<()> {
        let Some(FieldValue::String(message)) = event.get("message") else {
            return Ok(());
        };
        let sanitized = sanitize(message);
        let settings = self.settings.data_shared();
        let target = text(settings.get(if outgoing { "sendLang" } else { "targetLang" }));
        let source = if outgoing {
            "auto".into()
        } else {
            text(settings.get("sourceLang"))
        };
        let skipped = sanitized.is_empty() || self.detector.same_language(&sanitized, &target);
        let mut state = self.state.lock().unwrap();
        if state.closed {
            return Ok(());
        }
        let id = state.next;
        state.next = state
            .next
            .checked_add(1)
            .context("Translation request ID exhausted")?;
        if state.pending.len() >= 128 {
            anyhow::bail!("Native translation queue is full");
        }
        state.pending.insert(
            id,
            Job {
                name: name.into(),
                version,
                event: event.clone(),
                text: sanitized.clone(),
                outgoing,
            },
        );
        if skipped {
            state.ready.push_back(Completion {
                id,
                result: Ok(None),
            });
        } else if let Err(error) = self.backend.submit(Request {
            id,
            text: sanitized,
            target,
            source,
        }) {
            state.ready.push_back(Completion {
                id,
                result: Err(format!("{error:#}")),
            });
        }
        Ok(())
    }
    fn poll(&self, dispatch: &mut Dispatch) -> Result<()> {
        if !self.owner.is_active() {
            return Ok(());
        }
        let completed = {
            let mut state = self.state.lock().unwrap();
            if state.closed {
                return Ok(());
            }
            let mut completed: Vec<_> = state.ready.drain(..).collect();
            completed.extend(self.backend.take());
            completed
        };
        for completion in completed {
            let job = self.state.lock().unwrap().pending.remove(&completion.id);
            let Some(mut job) = job else { continue };
            let translated = match completion.result {
                Ok(Some(value)) if value != job.text => {
                    let value = if self.publisher == "eme" {
                        normalize_na(&value)
                    } else {
                        value
                    };
                    (!value.is_empty()).then_some(value)
                }
                Ok(_) => None,
                Err(error) => {
                    self.chat
                        .log(&format!("Error occurred during translation: {error}"));
                    None
                }
            };
            if let Some(translated) = translated {
                job.event.insert(
                    "message".into(),
                    FieldValue::String(if job.outgoing {
                        format!("<FONT>{translated}</FONT>")
                    } else {
                        format!("<FONT>(Translated) {translated}</FONT>")
                    }),
                );
                dispatch.write_message(job.outgoing, &job.name, Some(job.version), &job.event)?;
                if job.outgoing {
                    self.message(dispatch, &format!("Original message: {}", job.text))?;
                }
            } else if job.outgoing {
                dispatch.write_message(true, &job.name, Some(job.version), &job.event)?;
            }
        }
        Ok(())
    }
    fn close(&self) {
        let mut state = self.state.lock().unwrap();
        state.closed = true;
        state.pending.clear();
        state.ready.clear();
        drop(state);
        self.backend.close();
    }
    fn command(&self, dispatch: &mut Dispatch, args: &[String]) -> Result<()> {
        let language = args.get(1).map(String::as_str);
        let settings = self.settings.data_shared();
        let selector = args.first().map(|arg| arg.to_lowercase());
        let message = match selector.as_deref() {
            Some("source") | Some("target") => {
                let source = selector.as_deref() == Some("source");
                let label = if source { "Source" } else { "Target" };
                let key = if source { "sourceLang" } else { "targetLang" };
                let Some(language) = language.filter(|language| !language.is_empty()) else {
                    self.message(
                        dispatch,
                        &format!("{label} Language: {}.", text(settings.get(key))),
                    )?;
                    return Ok(());
                };
                if !known(language) {
                    format!("Error: {language} is not a valid language. See readme for available languages.{}",if source{" Recommended Setting: auto"}else{""})
                } else if !source && language == "auto" {
                    "Error: Target Language cannot be auto.".into()
                } else {
                    self.settings.change(key, json!(language), false)?;
                    self.message(dispatch, &format!("{label} Language set to: {language}."))?;
                    self.settings.save()?;
                    return Ok(());
                }
            }
            Some("send") => {
                let response = if let Some(language) = language {
                    if known(language) {
                        self.settings.change("sendMode", json!(true), false)?;
                        self.settings.change("sendLang", json!(language), false)?;
                        format!("Now translating outgoing messages to: {language}")
                    } else if language == "off" {
                        self.settings.change("sendMode", json!(false), false)?;
                        "Send Mode Disabled.".into()
                    } else if language == "on" {
                        self.settings.change("sendMode", json!(true), false)?;
                        format!(
                            "Send Mode Enabled. Now translating outgoing messages to {}.",
                            text(settings.get("sendLang"))
                        )
                    } else {
                        format!("Error: {language} is not a valid language. See readme for available languages.")
                    }
                } else {
                    let enabled = self.settings.toggle("sendMode", false)?;
                    format!(
                        "Send Mode: {}",
                        if enabled {
                            format!("enabled. Language: {}", text(settings.get("sendLang")))
                        } else {
                            "disabled.".into()
                        }
                    )
                };
                self.message(dispatch, &response)?;
                self.settings.save()?;
                return Ok(());
            }
            _ => {
                let enabled = self.settings.toggle("enabled", false)?;
                self.message(
                    dispatch,
                    &format!("Module {}", if enabled { "enabled" } else { "disabled" }),
                )?;
                self.settings.save()?;
                return Ok(());
            }
        };
        self.message(dispatch, &message)?;
        Ok(())
    }
}
pub(crate) fn install(
    root: &Path,
    runtime: &mut Runtime,
    owner: &Owner,
    dispatch: &mut Dispatch,
    chat: Arc<Chat>,
    services: &Services,
) -> Result<Port> {
    let model = services
        .model
        .clone()
        .context("Translate Chat requires native game state")?;
    let settings = services.settings.get("translate-chat")?;
    let factory = services
        .client
        .as_ref()
        .and_then(|client| client.translation.clone())
        .unwrap_or_else(backend::NativeFactory::production);
    let detector = Detector::load(&root.join("modules/translate-chat"))?;
    let backend = factory.create(services.wake.clone())?;
    let translator = Arc::new(Translator {
        state: Mutex::new(State {
            next: 0,
            pending: BTreeMap::new(),
            ready: VecDeque::new(),
            closed: false,
        }),
        settings: settings.clone(),
        detector,
        backend,
        model,
        chat,
        prefix: services.label("translate-chat", "translate-chat"),
        publisher: services.publisher.clone(),
        owner: owner.clone(),
    });
    for (name, version) in [
        (
            "S_CHAT",
            if dispatch.major_patch_version >= 108 {
                4
            } else {
                3
            },
        ),
        (
            "S_WHISPER",
            if dispatch.major_patch_version >= 108 {
                4
            } else {
                3
            },
        ),
        ("S_PRIVATE_CHAT", 1),
        ("C_WHISPER", 1),
        ("C_CHAT", 1),
    ] {
        let state = translator.clone();
        let outgoing = name.starts_with("C_");
        runtime.hook_parsed_readonly(
            owner,
            dispatch,
            name,
            version,
            HookOptions {
                order: if outgoing { 0.0 } else { 100.0 },
                ..Default::default()
            },
            move |dispatch, event, _, _| {
                if !state.settings.enabled("enabled")
                    || outgoing && !state.settings.enabled("sendMode")
                {
                    return None;
                }
                if !outgoing
                    && event
                        .get("gameId")
                        .and_then(FieldValue::as_u64)
                        .is_some_and(|id| state.model.me.is(id))
                {
                    return None;
                }
                if let Err(error) = state.start(name, version, event, outgoing) {
                    state
                        .chat
                        .log(&format!("Error occurred during translation: {error:#}"));
                    if outgoing {
                        let _ = dispatch.write_message(true, name, Some(version), event);
                    }
                }
                if outgoing {
                    Some(false)
                } else {
                    None
                }
            },
        )?;
    }
    let state = translator.clone();
    runtime.on(
        owner,
        "game.leave_loading_screen",
        false,
        move |_, dispatch, _| {
            if state.settings.enabled("sendMode") {
                state.message(
                    dispatch,
                    &format!(
                        "Send Mode Enabled. Translating outgoing messages to {}.",
                        text(state.settings.data_shared().get("sendLang"))
                    ),
                )?;
                state.message(dispatch, "Use \"/8 translate send off\" to disable it.")?;
            }
            Ok(())
        },
    )?;
    let state = translator.clone();
    runtime.register_command(owner, &["translate"], move |_, dispatch, args| {
        state.command(dispatch, args)?;
        Ok(Value::Null)
    })?;
    let state = translator.clone();
    let cleanup = translator.clone();
    Ok(Port {
        owner: owner.clone(),
        settings: Some(settings),
        save: true,
        cleanup: Some(Arc::new(move || cleanup.close())),
        poll: Some(Arc::new(move |dispatch| state.poll(dispatch))),
        save_state: None,
        restore_state: None,
    })
}
impl Drop for Translator {
    fn drop(&mut self) {
        self.close();
    }
}
