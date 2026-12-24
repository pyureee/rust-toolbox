use anyhow::{ensure, Result};
use serde_json::{json, Value};
pub fn defaults() -> Value {
    serde_json::from_str(include_str!("../../../native/assets/fps-defaults.json"))
        .expect("Compiled FPS defaults")
}
pub fn migrate(from: f64, to: f64, mut data: Value) -> Result<Value> {
    ensure!(
        from >= 0.0 && from.fract() == 0.0 && to == 19.0,
        "Unsupported FPS settings version"
    );
    let defaults = defaults();
    for version in (from as u32 + 1)..=19 {
        let mut assign = vec![];
        let mut remove = vec![];
        match version {
            3 => assign.extend(["HideBlacklistedAbnormalities", "HideBlacklistedProjectiles"]),
            4 => {
                remove.push("NoZoomingToNpc");
                assign.extend(["ActionScripts", "HideMonsterDeathAnimation"]);
            }
            5 => assign.extend(["HideOwnBlacklistedAbns", "OwnAbnormalsBlacklist"]),
            6 => assign.extend(["OwnAbnormalsBlacklist", "AbnormalitiesBlacklist"]),
            7 => {
                assign.push("AbnormalitiesBlacklist");
                remove.push("Fishing");
            }
            8 => {
                remove.extend(["ProjDebug", "AbnDebug"]);
                assign.push("PvpTraps");
            }
            9 => assign.push("Hit_All"),
            10 => remove.push("HideHpMpNumbers"),
            11 => {
                remove.push("Fishing");
                assign.push("HideHpNumbers");
                if let Some(old) = data.as_object_mut().unwrap().remove("HideHpMpNumbers") {
                    data["HideMpNumbers"] = old;
                } else {
                    data.as_object_mut().unwrap().remove("HideMpNumbers");
                }
            }
            12 | 13 | 14 => data["AbnormalitiesBlacklist"] = json!([]),
            15 => assign.extend(["HideMyServants", "HideOthersServants"]),
            16 => remove.extend(["ClassesNames", "RolesNames"]),
            17 => assign.extend(["StreamMode", "GuardianAutoChange"]),
            18 => assign.push("MuteOthersVoice"),
            19 => assign.push("HideServantBalloons"),
            _ => {
                data = defaults.clone();
                continue;
            }
        }
        data["_version"] = json!(version);
        for key in remove {
            data.as_object_mut().unwrap().remove(key);
        }
        for key in assign {
            data[key] = defaults[key].clone();
        }
    }
    Ok(data)
}
