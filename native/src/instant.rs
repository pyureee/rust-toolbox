use crate::{
    chat::Chat,
    game_model::Model,
    runtime::{Owner, Runtime},
    settings::Settings,
};
use anyhow::Result;
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, HashMap},
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex,
    },
};
use toolbox_core::{Dispatch, FieldValue, HookOptions, Name, ParsedHookOutcome};
pub(crate) const PURPOSES: &[&str] = &["enchant", "upgrade", "soulbind", "merge", "dismantle"];
pub struct Instant {
    runtime: Runtime,
    owner: Owner,
    settings: Arc<Settings>,
    last_rev: AtomicU64,
    model: Arc<Model>,
    hooks: Mutex<HashMap<String, Vec<u64>>>,
    enchanting: Mutex<Option<BTreeMap<Name, FieldValue>>>,
    upgrading: Mutex<Option<BTreeMap<Name, FieldValue>>>,
}
impl Instant {
    pub fn install(
        runtime: &mut Runtime,
        owner: &Owner,
        dispatch: &mut Dispatch,
        settings: Arc<Settings>,
        model: Arc<Model>,
        chat: Arc<Chat>,
        prefix: String,
    ) -> Result<Arc<Self>> {
        let initial_rev = settings.revision();
        let instance = Arc::new(Self {
            runtime: runtime.clone(),
            owner: owner.clone(),
            settings,
            last_rev: AtomicU64::new(initial_rev),
            hooks: Mutex::new(HashMap::new()),
            enchanting: Mutex::new(None),
            upgrading: Mutex::new(None),
            model,
        });
        for purpose in PURPOSES {
            if instance.settings.enabled(purpose) {
                instance.enable(dispatch, purpose)?;
            }
        }
        let weak = Arc::downgrade(&instance);
        runtime.register_command(owner, &["instant"], move |_, dispatch, args| {
            let instance = weak
                .upgrade()
                .ok_or_else(|| anyhow::anyhow!("Instant Everything unloaded"))?;
            let purpose = args.first().map(String::as_str).unwrap_or("");
            if !PURPOSES.contains(&purpose) {
                chat.message(
                    dispatch,
                    Some(&prefix),
                    &if purpose.is_empty() {
                        "Must specify mode!".into()
                    } else {
                        format!("Invalid mode: {purpose}!")
                    },
                )?;
                chat.message(
                    dispatch,
                    Some(&prefix),
                    &format!("Valid modes: {}", PURPOSES.join(", ")),
                )?;
                return Ok(json!({"show_settings":"instant-everything"}));
            }
            let enabled = instance.settings.enabled(purpose);
            if enabled {
                instance.disable(dispatch, purpose);
            } else {
                instance.enable(dispatch, purpose)?;
            }
            chat.message(
                dispatch,
                Some(&prefix),
                &format!(
                    "Instant {purpose} {}!",
                    if enabled { "disabled" } else { "enabled" }
                ),
            )?;
            instance.settings.change(purpose, json!(!enabled), true)?;
            instance
                .last_rev
                .store(instance.settings.revision(), Ordering::Release);
            Ok(Value::Null)
        })?;
        Ok(instance)
    }
    pub(crate) fn sync_settings(self: &Arc<Self>, dispatch: &mut Dispatch) -> Result<()> {
        let rev = self.settings.revision();
        if self.last_rev.load(Ordering::Acquire) == rev {
            return Ok(());
        }
        self.last_rev.store(rev, Ordering::Release);
        for purpose in PURPOSES {
            let want = self.settings.enabled(purpose);
            let have = self
                .hooks
                .lock()
                .unwrap()
                .get(*purpose)
                .is_some_and(|hooks| !hooks.is_empty());
            if want && !have {
                self.enable(dispatch, purpose)?;
            } else if !want && have {
                self.disable(dispatch, purpose);
            }
        }
        Ok(())
    }
    fn remember(&self, purpose: &str, id: u64) {
        self.hooks
            .lock()
            .unwrap()
            .entry(purpose.into())
            .or_default()
            .push(id);
    }
    fn block(&self, dispatch: &mut Dispatch, purpose: &str, name: &str) -> Result<()> {
        let id = self.runtime.clone().hook_event(
            &self.owner,
            dispatch,
            name,
            HookOptions::default(),
            |_, _| Some(false),
        )?;
        self.remember(purpose, id);
        Ok(())
    }
    fn disable(&self, dispatch: &mut Dispatch, purpose: &str) {
        let hooks = self
            .hooks
            .lock()
            .unwrap()
            .insert(purpose.into(), vec![])
            .unwrap_or_default();
        for hook in hooks {
            dispatch.unhook(hook);
        }
    }
    fn enable(self: &Arc<Self>, dispatch: &mut Dispatch, purpose: &str) -> Result<()> {
        match purpose {
            "enchant" | "upgrade" => {
                if (purpose == "enchant" && dispatch.major_patch_version < 61)
                    || (purpose == "upgrade" && dispatch.major_patch_version < 79)
                {
                    return Ok(());
                }
                let register = if purpose == "enchant" {
                    "C_REGISTER_ENCHANT_ITEM"
                } else {
                    "C_REGISTER_EVOLUTION_ITEM"
                };
                let start = if purpose == "enchant" {
                    "C_START_ENCHANT"
                } else {
                    "C_START_EVOLUTION"
                };
                let request = if purpose == "enchant" {
                    "C_REQUEST_ENCHANT"
                } else {
                    "C_REQUEST_EVOLUTION"
                };
                let enchant = purpose == "enchant";
                let instance = self.clone();
                let id = self.runtime.clone().hook_parsed(
                    &self.owner,
                    dispatch,
                    register,
                    1,
                    HookOptions::default(),
                    move |_, event, _, _| {
                        if enchant {
                            *instance.enchanting.lock().unwrap() = Some(event.clone());
                        } else {
                            *instance.upgrading.lock().unwrap() = Some(event.clone());
                        }
                        ParsedHookOutcome::Pass
                    },
                )?;
                self.remember(purpose, id);
                let instance = self.clone();
                let id = self.runtime.clone().hook_parsed(
                    &self.owner,
                    dispatch,
                    start,
                    1,
                    HookOptions::default(),
                    move |dispatch, event, _, _| {
                        let cached = if enchant {
                            instance.enchanting.lock().unwrap().clone()
                        } else {
                            instance.upgrading.lock().unwrap().clone()
                        };
                        if let Some(cached) = cached {
                            if event.get("contract") == cached.get("contract") {
                                let _ = dispatch.write_message(true, request, Some(1), &cached);
                                return ParsedHookOutcome::Silenced;
                            }
                        }
                        ParsedHookOutcome::Pass
                    },
                )?;
                self.remember(purpose, id);
                self.block(dispatch, purpose, request)?;
            }
            "soulbind" => {
                let owned = self.owner.clone();
                let id = self.runtime.clone().hook_parsed(
                    &self.owner,
                    dispatch,
                    "C_BIND_ITEM_BEGIN_PROGRESS",
                    1,
                    HookOptions::default(),
                    {
                        let runtime = self.runtime.clone();
                        move |dispatch, event, _, _| {
                            let contract = event
                                .get("contractId")
                                .map(crate::game_model::value)
                                .unwrap_or(Value::Null);
                            let _ = crate::packet::send(
                                dispatch,
                                "C_BIND_ITEM_EXECUTE",
                                1,
                                json!({"contractId":contract}),
                            );
                            let _ =
                                runtime
                                    .clone()
                                    .timer(&owned, 0, None, move |_, dispatch, _| {
                                        crate::packet::send(
                                            dispatch,
                                            "S_CANCEL_CONTRACT",
                                            1,
                                            json!({"type":32,"id":contract}),
                                        )?;
                                        Ok(())
                                    });
                            ParsedHookOutcome::Pass
                        }
                    },
                )?;
                self.remember(purpose, id);
                self.block(dispatch, purpose, "C_BIND_ITEM_EXECUTE")?;
            }
            "merge" => {
                let model = self.model.clone();
                let runtime = self.runtime.clone();
                let owned = self.owner.clone();
                let id = self.runtime.clone().hook_parsed(
                    &self.owner,
                    dispatch,
                    "S_REQUEST_CONTRACT",
                    1,
                    HookOptions::default(),
                    move |dispatch, event, _, _| {
                        let sender = event
                            .get("senderId")
                            .map(crate::game_model::value)
                            .and_then(|value| value.as_u64());
                        let kind = event.get("type").map(crate::game_model::value);
                        if kind != Some(json!(33)) || !sender.is_some_and(|id| model.me.is(id)) {
                            return ParsedHookOutcome::Pass;
                        }
                        let contract = event
                            .get("id")
                            .map(crate::game_model::value)
                            .unwrap_or(Value::Null);
                        let _ = crate::packet::send(
                            dispatch,
                            "C_MERGE_ITEM_EXECUTE",
                            1,
                            json!({"contractId":contract}),
                        );
                        let _ = runtime
                            .clone()
                            .timer(&owned, 0, None, move |_, dispatch, _| {
                                crate::packet::send(
                                    dispatch,
                                    "S_CANCEL_CONTRACT",
                                    1,
                                    json!({"type":33,"id":contract}),
                                )?;
                                Ok(())
                            });
                        ParsedHookOutcome::Pass
                    },
                )?;
                self.remember(purpose, id);
                self.block(dispatch, purpose, "C_MERGE_ITEM_EXECUTE")?;
            }
            "dismantle" => {
                if dispatch.major_patch_version >= 77 {
                    let id = self.runtime.clone().hook_parsed(
                        &self.owner,
                        dispatch,
                        "C_RQ_START_SOCIAL_ON_PROGRESS_DECOMPOSITION",
                        1,
                        HookOptions::default(),
                        |dispatch, event, _, _| {
                            let contract = event
                                .get("contract")
                                .map(crate::game_model::value)
                                .unwrap_or(Value::Null);
                            let _ = crate::packet::send(
                                dispatch,
                                "C_RQ_COMMIT_DECOMPOSITION_CONTRACT",
                                1,
                                json!({"contract":contract}),
                            );
                            ParsedHookOutcome::Silenced
                        },
                    )?;
                    self.remember(purpose, id);
                    self.block(dispatch, purpose, "C_RQ_COMMIT_DECOMPOSITION_CONTRACT")?;
                }
            }
            _ => {}
        }
        Ok(())
    }
}
