//! Backstabs Manager: a backstab without a target isn't used.
use anyhow::{Context, Result};
use serde_json::json;
use std::{
    collections::{BTreeMap, HashSet},
    path::Path,
    sync::{Arc, Mutex},
};
use toolbox_plugin::{
    chat::Chat,
    ports::{Millis, Port, Services},
    runtime::{Owner, Runtime},
    query::{Request, Ticket},
    Dispatch, FieldValue, HookOptions, ParsedHookOutcome,
};

fn install(
    _root: &Path,
    runtime: &mut Runtime,
    owner: &Owner,
    dispatch: &mut Dispatch,
    _chat: Arc<Chat>,
    _clock: Millis,
    services: &Services,
) -> Result<Port> {
    let mut port = Port::new(owner);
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
    Ok(port)
}
toolbox_plugin::export!("backstabs-manager", toolbox_plugin_backstabs_manager, install);
