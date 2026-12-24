use crate::{
    chat::Chat,
    ports::{Millis, Port, Services},
    query::{Request, Ticket},
    runtime::{Owner, Runtime},
};
use anyhow::{Context, Result};
use indexmap::IndexSet;
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, HashSet},
    fs,
    path::Path,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
};
use toolbox_core::{
    Dispatch, FieldValue, HookFilter, HookOptions, ParsedHookOutcome, RawHookOutcome,
};
pub(crate) fn install(
    id: &str,
    root: &Path,
    runtime: &mut Runtime,
    owner: &Owner,
    dispatch: &mut Dispatch,
    chat: Arc<Chat>,
    _clock: Millis,
    services: &Services,
) -> Result<Port> {
    if id == "ping-remover-legacy" {
        return crate::prediction::app::install(
            root, runtime, owner, dispatch, chat, _clock, services,
        );
    }
    if id == "ngsp_100" {
        return crate::ngsp::install(root, runtime, owner, dispatch, chat, _clock, services);
    }
    if id == "lotus-cycle" {
        return crate::lotus_cycle::install(root, runtime, owner, dispatch, chat, _clock, services);
    }
    if id == "packet-logger" {
        return crate::logger::install(root, runtime, owner, dispatch, chat, _clock, services);
    }
    if id == "battle-notify" {
        return crate::battle::install(root, runtime, owner, dispatch, chat, _clock, services);
    }
    if id == "macro-maker" {
        return crate::macro_maker::install(root, runtime, owner, dispatch, chat, _clock, services);
    }
    if id == "fps-utils" {
        return crate::fps::install(root, runtime, owner, dispatch, chat, _clock, services);
    }
    if id == "translate-chat" {
        return crate::translate::install(root, runtime, owner, dispatch, chat, services);
    }
    if id == "external-interface" {
        return crate::external::install(runtime, owner, dispatch, chat, services);
    }
    if id == "ping" {
        return crate::ping::install(root, runtime, owner, dispatch, chat, _clock, services);
    }
    if id == "auto-boss-cards" {
        return crate::auto_boss_cards::install(
            root, runtime, owner, dispatch, chat, _clock, services,
        );
    }
    if id == "resistance-tracker" {
        return crate::resistance_tracker::install(runtime, owner, dispatch, chat, _clock, services);
    }
    if id == "broker-watcher" {
        return crate::broker_watcher::install(root, runtime, owner, dispatch, chat, _clock, services);
    }
    if id == "card-fusion" {
        return crate::card_fusion::install(runtime, owner, dispatch, chat, services);
    }
    if id == "library" {
        let library = crate::library_state::Library::install(runtime, owner, dispatch, _clock)?;
        let saved = library.clone();
        let restored = library.clone();
        *services.library.lock().unwrap() = Some(library);
        let state = services.library.clone();
        return Ok(Port {
            owner: owner.clone(),
            settings: None,
            save: false,
            cleanup: Some(Arc::new(move || {
                *state.lock().unwrap() = None;
            })),
            poll: None,
            save_state: Some(Arc::new(move || saved.export_state())),
            restore_state: Some(Arc::new(move |value| restored.import_state(&value))),
        });
    }
    if id == "bugfix" {
        return crate::bugfix::install(runtime, owner, dispatch, services);
    }
    if id == "dynamic-day" {
        return crate::dynamic_day::install(root, runtime, owner, dispatch, chat, _clock, services);
    }
    if matches!(id, "auto-loot" | "auto-vanguard") {
        return crate::inventory_ports::install(id, runtime, owner, dispatch, chat, services);
    }
    if id == "auto-banker" {
        return crate::banker::install(root, runtime, owner, dispatch, chat, services);
    }
    if id == crate::achievements::ID {
        return crate::achievements::install(runtime, owner, dispatch, chat, services);
    }
    if id == crate::party_deaths::ID {
        return crate::party_deaths::install(runtime, owner, dispatch, chat, services);
    }
    if id == crate::scythe_counter::ID {
        return crate::scythe_counter::install(runtime, owner, dispatch, chat, services);
    }
    if id == crate::edge_ui::ID {
        return crate::edge_ui::install(root, runtime, owner, dispatch, chat, services);
    }
    if id == crate::preset_switch::ID {
        return crate::preset_switch::install(root, runtime, owner, dispatch, chat, _clock, services);
    }
    if id == crate::emulator_swapper::ID {
        return crate::emulator_swapper::install(root, runtime, owner, dispatch, chat, services);
    }
    if id == crate::tcc::ID {
        return crate::tcc::install(root, runtime, owner, dispatch, chat, services);
    }
    if id == "auto-wine" {
        return crate::auto_wine::install(root, runtime, owner, dispatch, chat, _clock, services);
    }
    if id == "true-everful-nostrum" {
        return crate::everful_nostrum::install(runtime, owner, dispatch, chat, services);
    }
    if id == "tera-guide" {
        return crate::guide::install(runtime, owner, dispatch, chat, _clock, services);
    }
    if matches!(id, crate::ninja_skill_effects::ID | crate::priest_colors::ID) {
        // Client mods: the native bridge installs their packages when the game starts.
        return Ok(Port { owner:owner.clone(),settings:None,save:false,cleanup:None,poll:None,save_state:None,restore_state:None });
    }
    if id == "tera-guide-core" {
        return Ok(Port { owner:owner.clone(),settings:None,save:false,cleanup:None,poll:None,save_state:None,restore_state:None });
    }
    if id == "auto-pot" {
        return crate::auto_pot::install(root, runtime, owner, dispatch, chat, services);
    }
    if id == "auto-pet" {
        return crate::auto_pet::install(root, runtime, owner, dispatch, chat, services);
    }
    if id == "generic-box-opener-item-user" {
        return crate::box_opener::install(runtime, owner, dispatch, chat, _clock, services);
    }
    if id == "auto-negotiate" {
        return crate::negotiate::install(runtime, owner, dispatch, chat, services);
    }
    if id == "itemcachelight" {
        return crate::item_cache::install(runtime, owner, dispatch);
    }
    if id == "pinger.js" {
        return crate::pinger::install(runtime, owner, dispatch, chat, _clock, services);
    }
    if id == "friendlist-fix" {
        return crate::friends::install(root, runtime, owner, dispatch);
    }
    if id == "yarm" {
        return crate::yarm::install(runtime, owner, dispatch, chat, services);
    }
    let mut port = Port {
        owner: owner.clone(),
        settings: None,
        save: false,
        cleanup: None,
        poll: None,
        save_state: None,
        restore_state: None,
    };
    let prefix = services.label(id, crate::ports::revisions_shared()[id]["label"].as_str().unwrap_or(id));
    match id {
        "instant-everything" => {
            let settings = services.settings.get(id)?;
            let model = services
                .model
                .clone()
                .context("Instant Everything requires native game state")?;
            let instance = crate::instant::Instant::install(
                runtime,
                owner,
                dispatch,
                settings.clone(),
                model,
                chat,
                prefix,
            )?;
            port.settings = Some(settings);
            port.save = true;
            let polled = instance.clone();
            port.poll = Some(Arc::new(move |dispatch| polled.sync_settings(dispatch)));
            port.cleanup = Some(Arc::new(move || {
                let _ = &instance;
            }));
        }
        "nomoreinventorylag-master" => {
            let model = services
                .model
                .clone()
                .context("Inventory Lag requires native game state")?;
            for name in ["C_SHOW_ITEMLIST", "S_INVEN_USERDATA", "S_ITEMLIST"] {
                let model = model.clone();
                runtime.hook_raw(
                    owner,
                    dispatch,
                    name,
                    HookOptions {
                        order: 10_000_000_000.0,
                        filter: HookFilter {
                            fake: None,
                            ..Default::default()
                        },
                        once: false,
                    },
                    move |_, _, _, _, _, _| {
                        if model.me.in_combat() {
                            RawHookOutcome::Silenced
                        } else {
                            RawHookOutcome::Allowed
                        }
                    },
                )?;
            }
        }
        "no-more-delayed-buffs" => {
            if dispatch.major_patch_version < 97 {
                chat.log("This mod fixes an x64 client issue and is unavailable on this patch.");
                return Ok(port);
            }
            let model = services
                .model
                .clone()
                .context("Delayed Buffs requires native game state")?;
            let begin = if dispatch.major_patch_version <= 106 {
                4
            } else {
                5
            };
            let refresh_fields = dispatch
                .flat_layout("S_ABNORMALITY_REFRESH", Some(2))
                .ok()
                .flatten()
                .and_then(|layout| Some((layout.field("target")?, layout.field("stacks")?)));
            runtime.hook_lazy_readonly(
                owner,
                dispatch,
                "S_ABNORMALITY_REFRESH",
                2,
                HookOptions {
                    order: 99999999.0,
                    filter: HookFilter {
                        fake: None,
                        ..Default::default()
                    },
                    once: false,
                },
                move |dispatch, view, _, _| {
                    if let (Some((f_target, f_stacks)), Some(reader)) =
                        (refresh_fields, view.flat())
                    {
                        let stacks = reader
                            .read_i64(f_stacks)
                            .and_then(|v| u64::try_from(v).ok())
                            .unwrap_or(0);
                        let target = reader.read_u64(f_target);
                        if stacks < 2 || !target.is_some_and(|id| model.me.is(id)) {
                            return None;
                        }
                    }
                    let Ok(event) = view.parsed(dispatch) else {
                        return None;
                    };
                    let stacks = event
                        .get("stacks")
                        .map(crate::game_model::value)
                        .and_then(|value| value.as_u64())
                        .unwrap_or(0);
                    let target = event
                        .get("target")
                        .map(crate::game_model::value)
                        .and_then(|value| value.as_u64());
                    if stacks < 2 || !target.is_some_and(|id| model.me.is(id)) {
                        return None;
                    }
                    let target = event.get("target").unwrap().clone();
                    let id = event.get("id").unwrap().clone();
                    let duration = event.get("duration").unwrap().clone();
                    let stacks_val = event.get("stacks").unwrap().clone();
                    let _ = dispatch.write_message(
                        false,
                        "S_ABNORMALITY_END",
                        Some(1),
                        &BTreeMap::from([
                            ("target".into(), target.clone()),
                            ("id".into(), id.clone()),
                        ]),
                    );
                    let _ = dispatch.write_message(
                        false,
                        "S_ABNORMALITY_BEGIN",
                        Some(begin),
                        &BTreeMap::from([
                            ("target".into(), target.clone()),
                            ("source".into(), target),
                            ("id".into(), id),
                            ("duration".into(), duration),
                            ("stacks".into(), stacks_val),
                        ]),
                    );
                    Some(false)
                },
            )?;
        }
        "anti-bodyblock" => {
            let members = Arc::new(Mutex::new(IndexSet::<u64>::new()));
            let cache = Arc::new(Mutex::new(BTreeMap::<toolbox_core::Name, FieldValue>::new()));
            let settings = services.settings.get(id)?;
            let enabled = Arc::new(AtomicBool::new(settings.enabled("enabled")));
            let interval = Arc::new(Mutex::new(None::<u64>));
            let saved_members = members.clone();
            let saved_enabled = enabled.clone();
            let restored_members = members.clone();
            let restored_enabled = enabled.clone();
            port.save_state = Some(Arc::new(move || {
                json!({
                    "members": saved_members.lock().unwrap().iter().copied().collect::<Vec<_>>(),
                    "enabled": saved_enabled.load(Ordering::Acquire),
                })
            }));
            port.restore_state = Some(Arc::new(move |value| {
                if let Some(arr) = value["members"].as_array() {
                    *restored_members.lock().unwrap() =
                        arr.iter().filter_map(Value::as_u64).collect();
                }
                if let Some(en) = value["enabled"].as_bool() {
                    restored_enabled.store(en, Ordering::Release);
                }
            }));
            let send: Arc<dyn Fn(&mut Dispatch) -> Result<()> + Send + Sync> = Arc::new({
                let members = members.clone();
                let cache = cache.clone();
                move |dispatch| {
                    let ids: Vec<_> = members.lock().unwrap().iter().copied().collect();
                    let cache = cache.lock().unwrap().clone();
                    for id in ids {
                        let mut packet = BTreeMap::from([
                            ("leader".into(), FieldValue::UInt64(id)),
                            ("unk4".into(), FieldValue::Byte(1)),
                        ]);
                        for key in ["unk1", "unk2", "unk3"] {
                            if let Some(value) = cache.get(key) {
                                packet.insert(key.into(), value.clone());
                            }
                        }
                        dispatch.write_message(false, "S_PARTY_INFO", Some(1), &packet)?;
                    }
                    Ok(())
                }
            });
            let gate = enabled.clone();
            let timer = interval.clone();
            let action = send.clone();
            let owned = owner.clone();
            runtime.on(owner, "game.enter_game", false, move |runtime, _, _| {
                if gate.load(Ordering::Acquire) {
                    let action = action.clone();
                    *timer.lock().unwrap() = Some(runtime.timer(
                        &owned,
                        5000,
                        Some(5000),
                        move |_, dispatch, _| action(dispatch),
                    )?);
                }
                Ok(())
            })?;
            let owned = owner.clone();
            runtime.register_command(owner, &["bb"], move |runtime, dispatch, _| {
                let old = !settings.toggle("enabled", true)?;
                enabled.store(!old, Ordering::Release);
                if !old {
                    let action = send.clone();
                    *interval.lock().unwrap() = Some(runtime.timer(
                        &owned,
                        5000,
                        Some(5000),
                        move |_, dispatch, _| action(dispatch),
                    )?);
                } else if let Some(id) = *interval.lock().unwrap() {
                    runtime.cancel_timer(id);
                }
                chat.message(
                    dispatch,
                    Some(&prefix),
                    &format!("Anti-bodyblock enabled: {}", !old),
                )?;
                Ok(Value::Null)
            })?;
            runtime.hook_parsed(
                owner,
                dispatch,
                "S_PARTY_INFO",
                1,
                HookOptions::default(),
                move |_, event, _, _| {
                    *cache.lock().unwrap() = event.clone();
                    ParsedHookOutcome::Pass
                },
            )?;
            runtime.hook_parsed(
                owner,
                dispatch,
                "S_PARTY_MEMBER_LIST",
                7,
                HookOptions::default(),
                move |_, event, _, _| {
                    let mut ids = members.lock().unwrap();
                    ids.clear();
                    if let Some(FieldValue::Array(members)) = event.get("members") {
                        for member in members {
                            if let FieldValue::Object(member) = member {
                                if member.get("online") == Some(&FieldValue::Bool(true)) {
                                    if let Some(FieldValue::UInt64(id)) = member.get("gameId") {
                                        ids.insert(*id);
                                    }
                                }
                            }
                        }
                    }
                    ParsedHookOutcome::Pass
                },
            )?;
        }
        "backstabs-manager" => {
            let model = services
                .model
                .clone()
                .context("Backstabs Manager requires native game state")?;
            let client = services
                .client
                .clone()
                .context("Backstabs Manager requires a client query provider")?;
            let skills = Arc::new(Mutex::new(HashSet::<u32>::new()));
            let pending = Arc::new(Mutex::new(Vec::<Ticket>::new()));
            let saved_skills = skills.clone();
            let restored_skills = skills.clone();
            port.save_state = Some(Arc::new(move || {
                json!({"skills": saved_skills.lock().unwrap().iter().copied().collect::<Vec<_>>()})
            }));
            port.restore_state = Some(Arc::new(move |value| {
                if let Some(arr) = value["skills"].as_array() {
                    *restored_skills.lock().unwrap() = arr
                        .iter()
                        .filter_map(|v| v.as_u64().map(|n| n as u32))
                        .collect();
                }
            }));
            let values = skills.clone();
            let requests = pending.clone();
            let owned = owner.clone();
            runtime.on(owner, "game.enter_game", false, move |_, _, _| {
                values.lock().unwrap().clear();
                let request = Request {
                    query: "/SkillData/Skill@templateId=?/".into(),
                    arguments: json!([model.me.snapshot()["templateId"]]),
                    find_all: true,
                    children: false,
                    attribute_filter: json!(["id", "type"]),
                };
                requests.lock().unwrap().push(client.queries.request(
                    client.client_id,
                    &owned,
                    request,
                    30_000,
                )?);
                Ok(())
            })?;
            let values = skills.clone();
            port.poll = Some(Arc::new(move |_| {
                let completed = {
                    let mut pending = pending.lock().unwrap();
                    let mut completed = vec![];
                    let mut index = 0;
                    while index < pending.len() {
                        if let Some(result) = pending[index].poll() {
                            completed.push(result);
                            pending.remove(index);
                        } else {
                            index += 1;
                        }
                    }
                    completed
                };
                for result in completed {
                    let data = result.map_err(anyhow::Error::msg)?;
                    for skill in data.as_array().context("Invalid skill query result")? {
                        if skill["attributes"]["type"]
                            .as_str()
                            .is_some_and(|kind| kind.eq_ignore_ascii_case("catchback"))
                        {
                            values.lock().unwrap().insert(
                                skill["attributes"]["id"]
                                    .as_u64()
                                    .context("Invalid skill ID")?
                                    as u32,
                            );
                        }
                    }
                }
                Ok(())
            }));
            runtime.hook_parsed(
                owner,
                dispatch,
                "C_START_TARGETED_SKILL",
                7,
                HookOptions {
                    order: -105.0,
                    ..Default::default()
                },
                move |dispatch, event, _, _| {
                    let target = event
                        .get("targets")
                        .and_then(|value| {
                            if let FieldValue::Array(values) = value {
                                Some(values)
                            } else {
                                None
                            }
                        })
                        .and_then(|targets| targets.first())
                        .and_then(FieldValue::as_object)
                        .and_then(|target| target.get("gameId"));
                    let skill = event.get("skill");
                    let id = match skill {
                        Some(FieldValue::SkillId(skill)) | Some(FieldValue::SkillId32(skill)) => {
                            Some(skill.id)
                        }
                        _ => None,
                    };
                    if target == Some(&FieldValue::UInt64(0))
                        && id.is_some_and(|id| skills.lock().unwrap().contains(&id))
                    {
                        let _ = dispatch.write_message(
                            false,
                            "S_CANNOT_START_SKILL",
                            Some(4),
                            &BTreeMap::from([("skill".into(), skill.unwrap().clone())]),
                        );
                        ParsedHookOutcome::Silenced
                    } else {
                        ParsedHookOutcome::Pass
                    }
                },
            )?;
        }
        "anywhere" => {
            for (alias, slot) in [("bank", 1), ("gbank", 3), ("petbank", 9), ("wardrobe", 12)] {
                runtime.register_command(owner, &[alias], move |_, dispatch, _| {
                    dispatch.write_message(
                        true,
                        "C_REQUEST_CONTRACT",
                        Some(1),
                        &BTreeMap::from([
                            ("type".into(), FieldValue::Int32(26)),
                            ("unk2".into(), FieldValue::Int32(0)),
                            ("unk3".into(), FieldValue::Int32(0)),
                            ("unk4".into(), FieldValue::Int32(slot)),
                            ("name".into(), FieldValue::String(String::new())),
                            ("data".into(), FieldValue::Bytes(vec![slot as u8, 0, 0, 0])),
                        ]),
                    )?;
                    Ok(Value::Null)
                })?;
            }
            runtime.register_command(owner, &["broker"], |_, dispatch, _| {
                dispatch.write_message(
                    false,
                    "S_NPC_MENU_SELECT",
                    Some(1),
                    &BTreeMap::from([("type".into(), FieldValue::UInt32(28))]),
                )?;
                Ok(Value::Null)
            })?;
            let owned = owner.clone();
            runtime.register_command(owner, &["contact"], move |runtime, dispatch, args| {
                if let Some(id) = args
                    .first()
                    .and_then(|arg| crate::js_number::bigint(arg).ok())
                    .filter(|id| id.nonzero)
                {
                    chat.message(
                        dispatch,
                        Some(&prefix),
                        &format!("Trying to contact NPC with ID: {}", id.decimal),
                    )?;
                    dispatch.write_message(
                        true,
                        "C_NPC_CONTACT",
                        Some(2),
                        &BTreeMap::from([("gameId".into(), FieldValue::UInt64(id.low))]),
                    )?;
                } else {
                    let chat = chat.clone();
                    let prefix = prefix.clone();
                    runtime.hook_parsed(
                        &owned,
                        dispatch,
                        "C_NPC_CONTACT",
                        2,
                        HookOptions {
                            once: true,
                            ..Default::default()
                        },
                        move |dispatch, event, _, _| {
                            let id = event
                                .get("gameId")
                                .map(crate::game_model::value)
                                .unwrap_or(Value::Null);
                            chat.log(&format!("NPC contact: {event:?}"));
                            let _ = chat.message(
                                dispatch,
                                Some(&prefix),
                                &format!("Contacted NPC with ID: {id}"),
                            );
                            ParsedHookOutcome::Pass
                        },
                    )?;
                }
                Ok(Value::Null)
            })?;
        }
        "justspamf" => {
            let settings = services.settings.get("justspamf")?;
            port.settings = Some(settings.clone());
            port.save = true;
            if dispatch.major_patch_version == 92 {
                let definition = fs::read_to_string(root.join("modules/justspamf/S_DIALOG.def"))?;
                dispatch.add_definition("S_DIALOG", 99, &definition, true)?;
            }
            let version = dispatch.get_compiled_definition("S_DIALOG", None)?.0;
            let gate = settings.clone();
            runtime.hook_parsed(
                owner,
                dispatch,
                "S_DIALOG",
                version,
                HookOptions::default(),
                move |_, event, _, _| {
                    if !gate.enabled("enabled") {
                        return ParsedHookOutcome::Pass;
                    }
                    let Some(FieldValue::Array(buttons)) = event.get_mut("buttons") else {
                        return ParsedHookOutcome::Pass;
                    };
                    if buttons.is_empty() {
                        return ParsedHookOutcome::Pass;
                    }
                    for button in buttons {
                        if let FieldValue::Object(button) = button {
                            let kind = button
                                .get("type")
                                .map(crate::game_model::value)
                                .and_then(|value| value.as_i64());
                            if kind.is_some_and(|kind| {
                                [1, 2, 3, 4, 5, 51, 53, 54, 55, 56, 63].contains(&kind)
                            }) {
                                let value = number_like(button.get("type"), 43);
                                button.insert("type".into(), value);
                            }
                        }
                    }
                    let value = number_like(event.get("type"), 1);
                    event.insert("type".into(), value);
                    ParsedHookOutcome::Modified
                },
            )?;
            runtime.register_command(owner, &["jsf"], move |_, dispatch, args| {
                if args.first().is_none_or(String::is_empty) {
                    let enabled = settings.toggle("enabled", true)?;
                    chat.message(
                        dispatch,
                        Some(&prefix),
                        if enabled { "enabled" } else { "disabled" },
                    )?;
                }
                Ok(Value::Null)
            })?;
        }
        "barsetrum.js" => {
            let model = services
                .model
                .clone()
                .context("Barsetrum requires native game state")?;
            let settings = services.settings.get(id)?;
            let enabled = Arc::new(AtomicBool::new(settings.enabled("enabled")));
            let gate = enabled.clone();
            runtime.register_command(owner, &["barsetrum"], move |_, dispatch, args| {
                if args.first().is_none_or(String::is_empty) {
                    let old = !settings.toggle("enabled", true)?;
                    enabled.store(!old, Ordering::Release);
                    chat.message(
                        dispatch,
                        Some(&prefix),
                        if old {
                            "barsetrum disabled."
                        } else {
                            "barsetrum enabled."
                        },
                    )?;
                }
                Ok(Value::Null)
            })?;
            for name in ["C_USE_PREMIUM_SLOT", "S_ABNORMALITY_BEGIN"] {
                let version = dispatch.get_compiled_definition(name, None)?.0;
                let model = model.clone();
                let enabled = gate.clone();
                let scheduler = runtime.clone();
                let owned = owner.clone();
                runtime.hook_parsed(
                    owner,
                    dispatch,
                    name,
                    version,
                    HookOptions::default(),
                    move |_, event, _, _| {
                        if !enabled.load(Ordering::Acquire) {
                            return ParsedHookOutcome::Pass;
                        }
                        let event = crate::game_model::packet(event);
                        let me = model.me.snapshot();
                        let trigger = if name == "C_USE_PREMIUM_SLOT" {
                            me["class"] == "assassin"
                                && event.get("set") == Some(&json!(533))
                                && event.get("slot") == Some(&json!(7))
                                && event.get("type") == Some(&json!(1))
                                && event.get("id") == Some(&json!(89067))
                        } else {
                            me["class"] == "berserker"
                                && event.get("target") == Some(&me["gameId"])
                                && event.get("id") == Some(&json!(401713))
                        };
                        if trigger {
                            let _ = scheduler
                                .clone()
                                .timer(&owned, 350, None, |_, dispatch, _| {
                                    dispatch.write_message(
                                        true,
                                        "C_USE_PREMIUM_SLOT",
                                        Some(1),
                                        &BTreeMap::from([
                                            ("set".into(), FieldValue::Int32(533)),
                                            ("slot".into(), FieldValue::Int32(9)),
                                            ("type".into(), FieldValue::Int32(1)),
                                            ("id".into(), FieldValue::Int32(150534)),
                                        ]),
                                    )?;
                                    Ok(())
                                });
                        }
                        ParsedHookOutcome::Pass
                    },
                )?;
            }
        }
        _ => anyhow::bail!("No native port for {id}"),
    }
    Ok(port)
}

fn number_like(previous: Option<&FieldValue>, value: u32) -> FieldValue {
    match previous {
        Some(FieldValue::Int32(_)) => FieldValue::Int32(value as i32),
        Some(FieldValue::UInt16(_)) => FieldValue::UInt16(value as u16),
        Some(FieldValue::Int16(_)) => FieldValue::Int16(value as i16),
        Some(FieldValue::Byte(_)) => FieldValue::Byte(value as u8),
        _ => FieldValue::UInt32(value),
    }
}
