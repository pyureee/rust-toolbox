//! Item Cache Light: holds back item lists that the game already has.
use anyhow::Result;
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    path::Path,
    sync::{Arc, Mutex},
};
use toolbox_plugin::{
    chat::Chat,
    ports::{Millis, Port, Services},
    runtime::{Owner, Runtime},
    Dispatch, FieldValue, HookFilter, HookOptions, ParsedHookOutcome, RawHookOutcome,
};

struct Pocket {
    length: u16,
    count: u16,
    fingerprints: HashSet<[u8; 32]>,
}
struct Container {
    money: u64,
    pockets: i32,
    learning: bool,
    entries: HashMap<i32, Pocket>,
}
struct Cache {
    game_id: Option<u64>,
    rebuilding: bool,
    suppressed: Option<Vec<Vec<u8>>>,
    containers: HashMap<i32, Container>,
}
fn install(
    _root: &Path,
    runtime: &mut Runtime,
    owner: &Owner,
    dispatch: &mut Dispatch,
    _chat: Arc<Chat>,
    _clock: Millis,
    _services: &Services,
) -> Result<Port> {
    let cache = Arc::new(Mutex::new(Cache {
        game_id: None,
        rebuilding: false,
        suppressed: None,
        containers: HashMap::new(),
    }));
    let reset = cache.clone();
    runtime.hook_parsed(
        owner,
        dispatch,
        "S_LOGIN",
        14,
        HookOptions::default(),
        move |_, event, _, _| {
            let mut cache = reset.lock().unwrap();
            cache.game_id = event.get("gameId").and_then(|field| {
                if let FieldValue::UInt64(id) = field {
                    Some(*id)
                } else {
                    None
                }
            });
            cache.containers.clear();
            cache.rebuilding = false;
            cache.suppressed = None;
            ParsedHookOutcome::Pass
        },
    )?;
    runtime.hook_raw(
        owner,
        dispatch,
        "S_ITEMLIST",
        HookOptions {
            order: 100.0,
            filter: HookFilter {
                fake: None,
                ..Default::default()
            },
            once: false,
        },
        move |dispatch, _, data, _, _, _| {
            if data.len() < 49 {
                return RawHookOutcome::Pass;
            }
            let u16_at = |at| u16::from_le_bytes([data[at], data[at + 1]]);
            let u64_at = |at| u64::from_le_bytes(data[at..at + 8].try_into().unwrap());
            let i32_at = |at| i32::from_le_bytes(data[at..at + 4].try_into().unwrap());
            let length = u16_at(0);
            let count = u16_at(4);
            let game_id = u64_at(8);
            let container_id = i32_at(16);
            let pocket_id = i32_at(20);
            let num_pockets = i32_at(24);
            let money = u64_at(32);
            let first = data[46] != 0;
            let more = data[47] != 0;
            let last = data[48] != 0;
            let replay = {
                let mut cache = cache.lock().unwrap();
                if cache.game_id != Some(game_id) || data[45] != 0 {
                    return RawHookOutcome::Pass;
                }
                if cache.rebuilding {
                    if last {
                        cache.rebuilding = false;
                    }
                    return RawHookOutcome::Pass;
                }
                let container = cache
                    .containers
                    .entry(container_id)
                    .or_insert_with(|| Container {
                        money,
                        pockets: num_pockets,
                        learning: true,
                        entries: HashMap::new(),
                    });
                let changed = !container.learning
                    && (container.money != money || container.pockets != num_pockets);
                let mut recover = changed;
                if !changed {
                    let pocket = container
                        .entries
                        .entry(pocket_id)
                        .or_insert_with(|| Pocket {
                            length,
                            count,
                            fingerprints: HashSet::new(),
                        });
                    let fingerprint: [u8; 32] = Sha256::digest(data).into();
                    if container.learning {
                        pocket.fingerprints.insert(fingerprint);
                        if last {
                            container.learning = false;
                        }
                        return RawHookOutcome::Pass;
                    }
                    recover = pocket.length != length
                        || pocket.count != count
                        || !pocket.fingerprints.contains(&fingerprint);
                }
                if recover {
                    cache.containers.clear();
                    cache.rebuilding = !last;
                    if !first {
                        cache.suppressed.take().unwrap_or_default()
                    } else {
                        cache.suppressed = None;
                        vec![]
                    }
                } else {
                    if first || cache.suppressed.is_none() {
                        cache.suppressed = Some(vec![]);
                    }
                    cache.suppressed.as_mut().unwrap().push(data.to_vec());
                    if !more {
                        cache.suppressed = None;
                    }
                    return RawHookOutcome::Silenced;
                }
            };
            // Replayed packets deliberately re-enter this raw hook, like toClient.
            for packet in replay {
                let _ = dispatch.write_raw_packet(false, packet);
            }
            cache.lock().unwrap().suppressed = None;
            RawHookOutcome::Pass
        },
    )?;
    Ok(Port::new(owner))
}
toolbox_plugin::export!("itemcachelight", toolbox_plugin_itemcachelight, install);
