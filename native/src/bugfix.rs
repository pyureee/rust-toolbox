//! Seven source Bugfix components, with server gates and owned deferred writes.
use crate::{
    ports::{Port, Services},
    runtime::{Owner, Runtime},
};
use anyhow::{Context, Result};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc, Mutex,
    },
};
use toolbox_core::{
    CowHookOutcome as C, Dispatch, FieldValue as F, HookFilter, HookOptions, RawHookOutcome as R,
};
type Event = BTreeMap<toolbox_core::Name, F>;
fn number(event: &Event, key: &str) -> u64 {
    event.get(key).and_then(F::as_u64).unwrap_or(0)
}
fn all(order: f64) -> HookOptions {
    HookOptions {
        order,
        filter: HookFilter {
            fake: None,
            ..Default::default()
        },
        once: false,
    }
}
fn latest(dispatch: &mut Dispatch, name: &str) -> Result<u32> {
    Ok(dispatch.get_compiled_definition(name, None)?.0)
}
pub(crate) fn install(
    runtime: &mut Runtime,
    owner: &Owner,
    dispatch: &mut Dispatch,
    services: &Services,
) -> Result<Port> {
    let model = services
        .model
        .clone()
        .context("Bugfix requires native game state")?;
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
    ] {
        runtime.hook_parsed_cow(
            owner,
            dispatch,
            name,
            version,
            HookOptions {
                order: 10.0,
                ..Default::default()
            },
            |_, event, _, _| {
                let Some(F::String(message)) = event.get("message") else {
                    return C::Pass;
                };
                let sanitized = sanitize(message);
                if *message != sanitized {
                    let mut updated = event.clone();
                    updated.insert("message".into(), F::String(sanitized));
                    C::Modified(updated)
                } else {
                    C::Pass
                }
            },
        )?;
    }
    if dispatch.major_patch_version >= 97 {
        let me = model.me.clone();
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
            all(99999999.0),
            move |dispatch, view, _, _| {
                if let (Some((f_target, f_stacks)), Some(reader)) = (refresh_fields, view.flat()) {
                    let stacks = reader
                        .read_i64(f_stacks)
                        .and_then(|v| u64::try_from(v).ok())
                        .unwrap_or(0);
                    if !me.is(reader.read_u64(f_target).unwrap_or(0)) || stacks < 2 {
                        return None;
                    }
                }
                let Ok(event) = view.parsed(dispatch) else {
                    return None;
                };
                if !me.is(number(event, "target")) || number(event, "stacks") < 2 {
                    return None;
                }
                let mut reply = event.clone();
                reply.insert("source".into(), event["target"].clone());
                let _ = dispatch.write_message(false, "S_ABNORMALITY_END", Some(1), &reply);
                let _ = dispatch.write_message(false, "S_ABNORMALITY_BEGIN", Some(begin), &reply);
                Some(false)
            },
        )?;
    }
    let server = services
        .client
        .as_ref()
        .map(|client| client.server_name.as_str())
        .unwrap_or("");
    if dispatch.major_patch_version >= 97 && server.contains("Tera Europe") {
        let events = Arc::new(Mutex::new(HashMap::<String, Event>::new()));
        let encounter = Arc::new(Mutex::new(HashSet::new()));
        let failsafe = Arc::new(Mutex::new(HashMap::<String, u64>::new()));
        let cache = encounter.clone();
        let version = latest(dispatch, "S_BOSS_GAGE_INFO")?;
        runtime.hook_parsed_readonly(
            owner,
            dispatch,
            "S_BOSS_GAGE_INFO",
            version,
            HookOptions::default(),
            move |_, event, _, _| {
                cache.lock().unwrap().insert(number(event, "id"));
                None
            },
        )?;
        let cache = encounter.clone();
        runtime.hook_raw(
            owner,
            dispatch,
            "S_LOAD_TOPO",
            HookOptions::default(),
            move |_, _, _, _, _, _| {
                cache.lock().unwrap().clear();
                R::Pass
            },
        )?;
        let begin = latest(dispatch, "S_ABNORMALITY_BEGIN")?;
        let refresh = latest(dispatch, "S_ABNORMALITY_REFRESH")?;
        let end = latest(dispatch, "S_ABNORMALITY_END")?;
        let cache = events.clone();
        let bosses = encounter.clone();
        let owned = owner.clone();
        let rt = runtime.clone();
        runtime.hook_parsed_readonly(
            owner,
            dispatch,
            "S_ABNORMALITY_BEGIN",
            begin,
            all(f64::INFINITY),
            move |_, event, _, _| {
                if bosses.lock().unwrap().contains(&number(event, "target")) {
                    let event = event.clone();
                    let _ = rt.clone().timer(&owned, 0, None, move |_, dispatch, _| {
                        dispatch.write_message(
                            false,
                            "S_ABNORMALITY_REFRESH",
                            Some(refresh),
                            &event,
                        )?;
                        Ok(())
                    });
                }
                cache.lock().unwrap().insert(
                    format!("{}{}", number(event, "target"), number(event, "id")),
                    event.clone(),
                );
                None
            },
        )?;
        let cache = events.clone();
        runtime.hook_parsed_readonly(
            owner,
            dispatch,
            "S_ABNORMALITY_END",
            end,
            all(f64::INFINITY),
            move |_, event, _, _| {
                cache.lock().unwrap().remove(&format!(
                    "{}{}",
                    number(event, "target"),
                    number(event, "id")
                ));
                None
            },
        )?;
        let owned = owner.clone();
        let rt = runtime.clone();
        runtime.hook_parsed_readonly(
            owner,
            dispatch,
            "S_ABNORMALITY_REFRESH",
            refresh,
            all(f64::INFINITY),
            move |dispatch, event, _, _| {
                if encounter.lock().unwrap().contains(&number(event, "target"))
                    || number(event, "id") == 10155020
                {
                    return None;
                }
                let key = format!("{}{}", number(event, "target"), number(event, "id"));
                let previous = {
                    let mut cache = events.lock().unwrap();
                    cache.get_mut(&key).map(|cached| {
                        cached.extend(event.clone());
                        cached.clone()
                    })
                };
                let Some(previous) = previous else {
                    return None;
                };
                let _ = dispatch.write_message(false, "S_ABNORMALITY_END", Some(end), &previous);
                let reply = previous.clone();
                let _ = rt.clone().timer(&owned, 10, None, move |_, dispatch, _| {
                    dispatch.write_message(false, "S_ABNORMALITY_BEGIN", Some(begin), &reply)?;
                    Ok(())
                });
                if let Some(timer) = failsafe.lock().unwrap().remove(&key) {
                    rt.clone().cancel_timer(timer);
                }
                let duration = number(&previous, "duration");
                let delay = if duration > 3600000 {
                    duration
                } else {
                    duration + 250
                };
                if let Ok(timer) = rt
                    .clone()
                    .timer(&owned, delay, None, move |_, dispatch, _| {
                        dispatch.write_message(false, "S_ABNORMALITY_END", Some(end), &previous)?;
                        Ok(())
                    })
                {
                    failsafe.lock().unwrap().insert(key, timer);
                }
                Some(false)
            },
        )?;
    }
    // Source dependency lookup is exact: ping-remover-legacy is not an alias.
    let enabled = services.labels.contains_key("ping-remover");
    if enabled {
        for (name, version) in [("S_ACTION_STAGE", 9), ("S_ACTION_END", 5)] {
            let me = model.me.clone();
            let game_id_field = dispatch
                .flat_layout(name, Some(version))
                .ok()
                .flatten()
                .and_then(|layout| layout.field("gameId"));
            runtime.hook_lazy_cow(
                owner,
                dispatch,
                name,
                version,
                HookOptions {
                    order: f64::INFINITY,
                    filter: HookFilter {
                        fake: Some(true),
                        ..Default::default()
                    },
                    once: false,
                },
                move |dispatch, view, _, _| {
                    if let (Some(f_gid), Some(reader)) = (game_id_field, view.flat()) {
                        if !me.is(reader.read_u64(f_gid).unwrap_or(0)) {
                            return C::Pass;
                        }
                    }
                    let Ok(event) = view.parsed(dispatch) else {
                        return C::Pass;
                    };
                    if !me.is(number(event, "gameId")) {
                        return C::Pass;
                    }
                    let skill = match event.get("skill") {
                        Some(F::SkillId(skill)) => skill.id,
                        _ => 0,
                    };
                    if skill == 70300
                        && number(event, "id") == 9999999
                        && (name != "S_ACTION_END" || number(event, "type") == 25)
                    {
                        return C::Pass;
                    }
                    let template = me.snapshot()["templateId"].as_u64().unwrap_or(0) as u32;
                    if number(event, "templateId") != u64::from(template) {
                        let mut updated = event.clone();
                        updated.insert("templateId".into(), F::UInt32(template));
                        C::Modified(updated)
                    } else {
                        C::Pass
                    }
                },
            )?;
        }
    }
    let abn_id_field = dispatch
        .flat_layout("S_ABNORMALITY_BEGIN", Some(4))
        .ok()
        .flatten()
        .and_then(|layout| layout.field("id"));
    runtime.hook_lazy_readonly(
        owner,
        dispatch,
        "S_ABNORMALITY_BEGIN",
        4,
        HookOptions {
            order: -10000.0,
            ..Default::default()
        },
        move |dispatch, view, _, _| {
            let id = match (abn_id_field, view.flat()) {
                (Some(field), Some(reader)) => reader.read_u64(field).unwrap_or(0),
                _ => view
                    .parsed(dispatch)
                    .ok()
                    .map(|event| number(event, "id"))
                    .unwrap_or(0),
            };
            if id == 905649 {
                Some(false)
            } else {
                None
            }
        },
    )?;
    if server.contains("MT") {
        let boss = Arc::new(AtomicU64::new(0));
        let cache = boss.clone();
        let spawn_fields = dispatch
            .flat_layout("S_SPAWN_NPC", Some(11))
            .ok()
            .flatten()
            .and_then(|layout| {
                Some((
                    layout.field("huntingZoneId")?,
                    layout.field("templateId")?,
                    layout.field("gameId")?,
                ))
            });
        runtime.hook_lazy_readonly(
            owner,
            dispatch,
            "S_SPAWN_NPC",
            11,
            HookOptions {
                order: -10000.0,
                ..Default::default()
            },
            move |dispatch, view, _, _| {
                let (hz, tid, gid) = match (spawn_fields, view.flat()) {
                    (Some((f_hz, f_tid, f_gid)), Some(reader)) => (
                        reader.read_u64(f_hz).unwrap_or(0),
                        reader.read_u64(f_tid).unwrap_or(0),
                        reader.read_u64(f_gid).unwrap_or(0),
                    ),
                    _ => {
                        let Ok(event) = view.parsed(dispatch) else {
                            return None;
                        };
                        (
                            number(event, "huntingZoneId"),
                            number(event, "templateId"),
                            number(event, "gameId"),
                        )
                    }
                };
                if matches!(
                    (hz, tid),
                    (759, 1003) | (75, 91003) | (7, 591003) | (759100, 3)
                ) {
                    cache.store(gid, Ordering::Release);
                }
                None
            },
        )?;
        let cache = boss.clone();
        let despawn_gid = dispatch
            .flat_layout("S_DESPAWN_NPC", Some(3))
            .ok()
            .flatten()
            .and_then(|layout| layout.field("gameId"));
        runtime.hook_lazy_readonly(
            owner,
            dispatch,
            "S_DESPAWN_NPC",
            3,
            HookOptions {
                order: -10000.0,
                ..Default::default()
            },
            move |dispatch, view, _, _| {
                let target = cache.load(Ordering::Acquire);
                if target == 0 {
                    return None;
                }
                let gid = match (despawn_gid, view.flat()) {
                    (Some(field), Some(reader)) => reader.read_u64(field).unwrap_or(0),
                    _ => view
                        .parsed(dispatch)
                        .ok()
                        .map(|event| number(event, "gameId"))
                        .unwrap_or(0),
                };
                if gid == target {
                    let _ = cache.compare_exchange(target, 0, Ordering::AcqRel, Ordering::Relaxed);
                }
                None
            },
        )?;
        let stage_gid = dispatch
            .flat_layout("S_ACTION_STAGE", Some(9))
            .ok()
            .flatten()
            .and_then(|layout| layout.field("gameId"));
        runtime.hook_lazy_cow(
            owner,
            dispatch,
            "S_ACTION_STAGE",
            9,
            HookOptions {
                order: -10000.0,
                ..Default::default()
            },
            move |dispatch, view, _, _| {
                let target = boss.load(Ordering::Acquire);
                if target == 0 {
                    return C::Pass;
                }
                if let (Some(field), Some(reader)) = (stage_gid, view.flat()) {
                    if reader.read_u64(field).unwrap_or(0) != target {
                        return C::Pass;
                    }
                }
                let Ok(event) = view.parsed(dispatch) else {
                    return C::Pass;
                };
                let skill = match event.get("skill") {
                    Some(F::SkillId(skill)) => skill.id,
                    _ => 0,
                };
                if number(event, "gameId") == target && skill == 1301 {
                    let angle = match event.get("w") {
                        Some(F::Angle(value)) => *value,
                        _ => 0.0,
                    };
                    let mut updated = event.clone();
                    if let Some(F::Vec3(loc)) = updated.get_mut("loc") {
                        loc.x += angle.cos() * 2500.0;
                        loc.y += angle.sin() * 2500.0;
                    }
                    C::Modified(updated)
                } else {
                    C::Pass
                }
            },
        )?;
    }
    if dispatch.major_patch_version >= 90 {
        let passthrough = Arc::new(AtomicBool::new(false));
        let queue = Arc::new(Mutex::new(Vec::<Vec<u8>>::new()));
        let gate = passthrough.clone();
        runtime.hook_event(
            owner,
            dispatch,
            "S_LOGIN",
            HookOptions::default(),
            move |_, _| {
                gate.store(false, Ordering::Release);
                None
            },
        )?;
        let gate = passthrough.clone();
        let pending = queue.clone();
        runtime.hook_raw(
            owner,
            dispatch,
            "S_JOIN_PRIVATE_CHANNEL",
            HookOptions::default(),
            move |_, _, data, _, _, _| {
                if gate.load(Ordering::Acquire) {
                    R::Pass
                } else {
                    pending.lock().unwrap().push(data.to_vec());
                    R::Silenced
                }
            },
        )?;
        let owned = owner.clone();
        let rt = runtime.clone();
        runtime.hook_event(
            owner,
            dispatch,
            "S_REPLY_CLIENT_CHAT_OPTION_SETTING",
            HookOptions::default(),
            move |_, _| {
                let pending = std::mem::take(&mut *queue.lock().unwrap());
                for (index, data) in pending.into_iter().enumerate() {
                    let _ = rt.clone().timer(
                        &owned,
                        2000 + 250 * index as u64,
                        None,
                        move |_, dispatch, _| {
                            dispatch.write_raw_packet(false, data.clone())?;
                            Ok(())
                        },
                    );
                }
                passthrough.store(true, Ordering::Release);
                None
            },
        )?;
    }
    #[derive(PartialEq)]
    struct LastLocation {
        w: Option<F>,
        look_direction: Option<F>,
        loc: Option<F>,
        dest: Option<F>,
        jump_distance: Option<F>,
        in_shuttle: Option<F>,
        kind: Option<F>,
    }
    let last = Arc::new(Mutex::new(None::<LastLocation>));
    let loc_fields = dispatch
        .flat_layout("C_PLAYER_LOCATION", Some(5))
        .ok()
        .flatten()
        .and_then(|layout| {
            Some([
                layout.field("w")?,
                layout.field("lookDirection")?,
                layout.field("loc")?,
                layout.field("dest")?,
                layout.field("jumpDistance")?,
                layout.field("inShuttle")?,
                layout.field("type")?,
            ])
        });
    runtime.hook_lazy_readonly(
        owner,
        dispatch,
        "C_PLAYER_LOCATION",
        5,
        HookOptions {
            order: -90.0,
            ..Default::default()
        },
        move |dispatch, view, _, _| {
            let current = match (loc_fields, view.flat()) {
                (Some(fields), Some(reader)) => LastLocation {
                    w: reader.read_field(fields[0]),
                    look_direction: reader.read_field(fields[1]),
                    loc: reader.read_field(fields[2]),
                    dest: reader.read_field(fields[3]),
                    jump_distance: reader.read_field(fields[4]),
                    in_shuttle: reader.read_field(fields[5]),
                    kind: reader.read_field(fields[6]),
                },
                _ => {
                    let Ok(event) = view.parsed(dispatch) else {
                        return None;
                    };
                    LastLocation {
                        w: event.get("w").cloned(),
                        look_direction: event.get("lookDirection").cloned(),
                        loc: event.get("loc").cloned(),
                        dest: event.get("dest").cloned(),
                        jump_distance: event.get("jumpDistance").cloned(),
                        in_shuttle: event.get("inShuttle").cloned(),
                        kind: event.get("type").cloned(),
                    }
                }
            };
            let mut previous = last.lock().unwrap();
            if previous.as_ref() == Some(&current) {
                return Some(false);
            }
            *previous = Some(current);
            None
        },
    )?;
    Ok(Port {
        owner: owner.clone(),
        settings: None,
        save: false,
        cleanup: None,
        poll: None,
        save_state: None,
        restore_state: None,
    })
}
fn allowed(tag: &str) -> bool {
    if matches!(tag, "FONT" | "/FONT" | "/ChatLinkAction") {
        return true;
    }
    if let Some(value) = tag
        .strip_prefix("ChatLinkAction param=\"")
        .and_then(|v| v.strip_suffix('"'))
    {
        return !value.is_empty();
    }
    let lower = tag.to_ascii_lowercase();
    let Some(mut body) = lower.strip_prefix("font ") else {
        return false;
    };
    if let Some(tail) = body.strip_prefix("face=\"$chatfont\" size=\"18\" ") {
        body = tail;
    }
    if let Some(head) = body.strip_suffix(" kerning=\"0\"") {
        body = head;
    }
    body.strip_prefix("color=\"#")
        .and_then(|v| v.strip_suffix('"'))
        .is_some_and(|color| {
            (1..=6).contains(&color.len()) && color.bytes().all(|b| b.is_ascii_hexdigit())
        })
}
fn sanitize(message: &str) -> String {
    let mut output = String::new();
    let mut at = 0;
    while let Some(offset) = message[at..].find('<') {
        let start = at + offset;
        output.push_str(&message[at..start]);
        let tail = &message[start + 1..];
        let end = tail
            .char_indices()
            .skip(1)
            .find(|(_, c)| *c == '>')
            .map(|(i, _)| i);
        let newline = tail.find(['\n', '\r', '\u{2028}', '\u{2029}']);
        if let Some(end) = end.filter(|end| *end > 0 && newline.is_none_or(|line| line > *end)) {
            let tag = &tail[..end];
            if allowed(tag) {
                output.push_str(&message[start..start + end + 2]);
            }
            at = start + end + 2;
        } else {
            output.push('<');
            at = start + 1;
        }
    }
    output.push_str(&message[at..]);
    output
}
