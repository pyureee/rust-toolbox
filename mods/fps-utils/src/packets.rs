use super::engine::*;
use toolbox_plugin::runtime::{Owner, Runtime};
use anyhow::Result;
use serde_json::{json, Value};
use std::{
    borrow::Cow,
    sync::{Arc, Mutex},
};
use toolbox_plugin::{
    CowHookOutcome, Dispatch, FieldValue as F, HookFilter, HookOptions, ParsedHookOutcome as P,
    RawHookOutcome,
};
fn packet(name: &str, version: u32, event: Value) -> Effect {
    Effect::Packet(name.into(), version, event)
}
fn location(event: &Packet) -> Effect {
    packet(
        "S_USER_LOCATION",
        5,
        json!({"gameId":value(event,"gameId"),"loc":position(event,"loc"),"w":value(event,"w"),"speed":300,"dest":position(event,"loc"),"type":7}),
    )
}
fn zero_skill(event: &mut Packet) {
    if let Some(F::SkillId(skill)) | Some(F::SkillId32(skill)) = event.get_mut("skill") {
        skill.id = 0;
    }
    for key in [
        "templateId",
        "time",
        "type",
        "noctEffect",
        "superArmorId",
        "hitCylinderId",
    ] {
        set(event, key, json!(0));
    }
    for key in ["crit", "stackExplode", "superArmor"] {
        set(event, key, json!(false));
    }
}
fn skill_id(event: &Packet) -> u32 {
    match event.get("skill") {
        Some(F::SkillId(skill)) | Some(F::SkillId32(skill)) => skill.id,
        _ => 0,
    }
}
fn vec_update(event: &mut Packet, from: &Packet, dest: bool) {
    if let Some(loc) = from.get(if dest { "dest" } else { "loc" }) {
        event.insert("loc".into(), loc.clone());
    }
    if let Some(w) = from.get("w") {
        event.insert("w".into(), w.clone());
    }
}
/// Whether the settings hide this player.
pub(super) fn user_blocked(cfg: &Value, party: &[String], event: &Packet, name: &str) -> bool {
    let mut class_buf = [0u8; 10];
    let class = fmt_u32(number(event, "templateId") as u32 % 100, &mut class_buf);
    super::ui::strict(&cfg["Mode"], &json!(3))
        || super::ui::array(&cfg["PlayersBlacklist"])
            .iter()
            .filter_map(Value::as_str)
            .any(|v| v.eq_ignore_ascii_case(name) || !name.is_ascii() && v.to_lowercase() == name.to_lowercase())
        || flag(&cfg["ClassesData"][class], "isHidden")
        || (flag(cfg, "OnlyParty") && !party.iter().any(|member| member == name))
}
impl Engine {
    /// Whether the settings hide this NPC, firework or summoned creature.
    pub(super) fn npc_blocked(&self, cfg: &Value, my_id: Option<u64>, event: &Packet) -> bool {
        let zone_u64 = event.get("huntingZoneId").and_then(F::as_u64);
        let tpl_u64 = event.get("templateId").and_then(F::as_u64);
        let zone_num = zone_u64
            .map(|z| z as f64)
            .unwrap_or_else(|| number(event, "huntingZoneId"));
        let tpl_num = tpl_u64
            .map(|t| t as f64)
            .unwrap_or_else(|| number(event, "templateId"));
        let blacklisted = flag(cfg, "HideBlacklistedNpcs")
            && super::ui::array(&cfg["NpcsBlacklist"]).iter().any(|entry| {
                toolbox_plugin::js_number::number(&entry["zone"]) == zone_num
                    && toolbox_plugin::js_number::number(&entry["templateId"]) == tpl_num
            });
        let invisible = match (zone_u64, tpl_u64) {
            (Some(z), Some(t)) => self
                .data
                .index
                .invisible_npcs
                .get(&z)
                .is_some_and(|set| set.contains(&t)),
            _ => {
                let zone = value(event, "huntingZoneId");
                let template = value(event, "templateId");
                has(&self.data.misc["InvisibleNpcs"][zone.to_string()], &template)
            }
        };
        let own = my_id == Some(gid(event, "owner"));
        let user_zone = zone_u64.is_some() && zone_u64 == self.data.index.user_npcs_hz_id;
        let firework = flag(cfg, "HideFireworks")
            && user_zone
            && tpl_u64.is_some_and(|t| self.data.index.fireworks.contains(&t));
        let summon = user_zone
            && tpl_u64.is_some_and(|t| self.data.index.user_npcs.contains(&t))
            && flag(cfg, if own { "HideMySummons" } else { "HideOthersSummons" });
        blacklisted || invisible || firework || summon
    }
    pub(super) fn packet(
        self: &Arc<Self>,
        name: &str,
        event: &mut Cow<'_, Packet>,
        secondary: bool,
    ) -> Result<(P, Vec<Effect>)> {
        let flags = self.flags();
        if secondary {
            if !flags.show_style && !flags.hide_guild_logos && !flags.mute_others_voice {
                return Ok((P::Pass, vec![]));
            }
            let cfg = self.settings.data_shared();
            return Ok((
                if self.appearance(event.to_mut(), &cfg) {
                    P::Modified
                } else {
                    P::Pass
                },
                vec![],
            ));
        }
        let mut effects = vec![];
        let mut outcome = P::Pass;
        let id = gid(event, "gameId");
        let mut state = self.state.lock().unwrap();
        let my_id = state.me;
        let me = |id| my_id == Some(id);
        if name == "S_ABNORMALITY_BEGIN" && state.abnormal_debug {
            let abnormal = number(event, "id") as u32;
            for (who, kind, from) in [
                (gid(event, "target"), "Applied", "on"),
                (gid(event, "source"), "Started", "from"),
            ] {
                if me(who) {
                    effects.push(Effect::Log(self.debug(
                        "Abnormality",
                        kind,
                        from,
                        &state.name,
                        abnormal,
                    )));
                }
            }
            for (who, kind, from) in [
                (gid(event, "target"), "Applied", "on"),
                (gid(event, "source"), "Started", "from"),
            ] {
                if let Some(user) = state.users.get(&who) {
                    effects.push(Effect::Log(self.debug(
                        "Abnormality",
                        kind,
                        from,
                        &string(&user.lock().unwrap(), "name"),
                        abnormal,
                    )));
                }
            }
        }
        if matches!(name, "S_START_USER_PROJECTILE" | "S_SPAWN_PROJECTILE")
            && state.projectile_debug
            && !(name == "S_SPAWN_PROJECTILE"
                && matches!(event.get("skill"),Some(F::SkillId(skill))if skill.npc))
        {
            let kind = if name == "S_START_USER_PROJECTILE" {
                "Started"
            } else {
                "Spawned"
            };
            if me(id) {
                effects.push(Effect::Log(self.debug(
                    "Projectile",
                    kind,
                    "from",
                    &state.name,
                    skill_id(event),
                )));
            }
            if let Some(user) = state.users.get(&id) {
                effects.push(Effect::Log(self.debug(
                    "Projectile",
                    kind,
                    "from",
                    &string(&user.lock().unwrap(), "name"),
                    skill_id(event),
                )));
            }
        }
        match name {
            "S_LOGIN" => {
                let name = string(event, "name");
                if state.name != name {
                    state.previous_raid = None;
                }
                state.previous_guardian = None;
                state.me = Some(id);
                state.name = name;
                state.projectile_debug = false;
                state.abnormal_debug = false;
                if self.settings.enabled("StreamMode") {
                    self.chat.log("\x1b[94mINFO\x1b[34m [FPS-UTILS]\x1b[39m - Steam Mode is enabled, No messages will be sent in-game messages until its disabled.");
                }
            }
            "S_LOAD_TOPO" => {
                state.users.clear();
                state.hidden_users.clear();
                state.npcs.clear();
                state.hidden_npcs.clear();
                state.achievements = 2;
                if state.projectile_debug {
                    effects.push(Effect::Message(format!("<font color=\"{}\">Auto Disabled</font> projectile debug, to reduce the unneeded spam.",self.color("HPkC"))));
                    state.projectile_debug = false;
                }
                if state.abnormal_debug {
                    effects.push(Effect::Message(format!("<font color=\"{}\">Auto Disabled</font> abnormalities debug, to reduce the unneeded spam.",self.color("HPkC"))));
                    state.abnormal_debug = false;
                }
            }
            "S_LEAVE_PARTY" => {
                let cfg = self.settings.data_shared();
                if flag(&cfg, "OnlyParty") {
                    let ids: Vec<_> = super::commands::ids(&state.users)
                        .into_iter()
                        .filter(|id| {
                            state
                                .party
                                .contains(&string(&state.users[id].lock().unwrap(), "name"))
                        })
                        .collect();
                    for id in ids {
                        if let Some(cached) = state.users.get(&id).cloned() {
                            state.hidden_users.insert(id, cached);
                            effects.push(packet(
                                "S_DESPAWN_USER",
                                3,
                                json!({"gameId":id,"type":1}),
                            ));
                        }
                    }
                }
                state.party.clear();
                if flag(&cfg, "RaidAutoChange") {
                    if super::ui::strict(&cfg["Mode"], &json!(2)) {
                        if let Some(previous) = state.previous_raid.take() {
                            effects.push(Effect::Command(vec![
                                "mode".into(),
                                super::ui::string(&previous),
                            ]));
                        }
                    } else {
                        state.previous_raid = None;
                    }
                }
            }
            "S_MOUNT_VEHICLE" => {
                if !me(id) {
                    if let Some(cache) = state.users.get(&id) {
                        set(&mut cache.lock().unwrap(), "mount", value(event, "id"));
                    }
                    if let Some(cache) = state.hidden_users.get(&id) {
                        set(&mut cache.lock().unwrap(), "mount", value(event, "id"));
                    }
                    if flags.show_style {
                        set(event.to_mut(), "id", self.data.misc["MountToReplaceId"].clone());
                        outcome = P::Modified;
                    }
                }
            }
            "S_UNMOUNT_VEHICLE" => {
                if !me(id) {
                    update(&mut state.users, id, |e| set(e, "mount", json!(0)));
                    update(&mut state.hidden_users, id, |e| set(e, "mount", json!(0)));
                }
            }
            "C_SET_VISIBLE_RANGE" => state.range = value(event, "range"),
            "S_START_ACTION_SCRIPT" => {
                if flags.action_scripts {
                    let important = event
                        .get("script")
                        .and_then(F::as_u64)
                        .map_or_else(
                            || {
                                has(
                                    &self.data.misc["ImportantActionScripts"],
                                    &value(event, "script"),
                                )
                            },
                            |script| self.data.index.important_action_scripts.contains(&script),
                        );
                    if !important {
                        outcome = P::Silenced;
                    }
                }
            }
            "S_LOADING_SCREEN_CONTROL_INFO" => {
                if flags.mode_ge_2 {
                    outcome = P::Silenced;
                }
            }
            "S_UPDATE_ACHIEVEMENT_PROGRESS" => {
                if state.achievements > 0 {
                    state.achievements -= 1;
                } else if let Some(F::Array(achievements)) = event.get("achievements") {
                    for achievement in achievements {
                        if let F::Object(obj) = achievement {
                            let is_spam = obj
                                .get("id")
                                .and_then(F::as_u64)
                                .is_some_and(|aid| self.data.index.spam_ach_ids.contains(&aid));
                            let empty_reqs = match obj.get("requirements") {
                                Some(F::Array(reqs)) => reqs.is_empty(),
                                _ => true,
                            };
                            if is_spam || empty_reqs {
                                outcome = P::Silenced;
                                break;
                            }
                        } else {
                            outcome = P::Silenced;
                            break;
                        }
                    }
                }
            }
            "S_ITEM_CUSTOM_STRING" => {
                let empty = match event.get("customStrings") {
                    Some(F::Array(arr)) => arr.is_empty(),
                    _ => true,
                };
                if empty {
                    outcome = P::Silenced;
                }
            }
            "S_SOCIAL" => {
                let target = gid(event, "target");
                if !me(target)
                    && (state.hidden_users.contains_key(&target)
                        || state.hidden_npcs.contains_key(&target))
                {
                    outcome = P::Silenced;
                }
            }
            "S_GUILD_NAME" => {
                if flags.hide_guild_logos {
                    set(event.to_mut(), "guildLogo", json!(""));
                    outcome = P::Modified;
                }
            }
            "S_APPLY_TITLE" | "S_USER_EXTERNAL_CHANGE" => {
                if !me(id) && flags.show_style {
                    outcome = P::Silenced;
                }
            }
            "S_IMAGE_DATA" => {
                if flags.hide_guild_logos {
                    outcome = P::Silenced;
                }
            }
            "S_SPAWN_USER" => {
                let cfg = self.settings.data_shared();
                let mut cached = event.as_ref().clone();
                set(&mut cached, "spawnFx", json!(1));
                let name = string(event, "name");
                if user_blocked(&cfg, &state.party, event, &name) {
                    let cached = Arc::new(Mutex::new(cached));
                    state.users.insert(id, cached.clone());
                    state.hidden_users.insert(id, cached);
                    outcome = P::Silenced;
                } else {
                    if (flags.show_style || flags.hide_guild_logos || flags.mute_others_voice)
                        && self.appearance(event.to_mut(), &cfg)
                    {
                        set(event.to_mut(), "spawnFx", json!(1));
                        cached = event.as_ref().clone();
                        outcome = P::Modified;
                    }
                    state.users.insert(id, Arc::new(Mutex::new(cached)));
                }
            }
            "S_DESPAWN_USER" => {
                state.users.shift_remove(&id);
                state.hidden_users.shift_remove(&id);
            }
            "S_USER_LOCATION" => {
                update(&mut state.users, id, |e| vec_update(e, event, true));
                if state.hidden_users.contains_key(&id) {
                    update(&mut state.hidden_users, id, |e| vec_update(e, event, true));
                    outcome = P::Silenced;
                }
            }
            "S_USER_STATUS" => {
                update(&mut state.users, id, |e| {
                    set(e, "status", value(event, "status"))
                });
                if state.hidden_users.contains_key(&id) {
                    update(&mut state.hidden_users, id, |e| {
                        set(e, "status", value(event, "status"))
                    });
                    outcome = P::Silenced;
                }
            }
            "S_DEAD_LOCATION" => {
                for cache in [state.users.get(&id), state.hidden_users.get(&id)]
                    .into_iter()
                    .flatten()
                {
                    if let Some(loc) = event.get("loc") {
                        cache.lock().unwrap().insert("loc".into(), loc.clone());
                    }
                }
            }
            "S_USER_MOVETYPE" => {
                update(&mut state.users, id, |e| {
                    if let Some(w) = event.get("w") {
                        e.insert("w".into(), w.clone());
                    }
                });
                if state.hidden_users.contains_key(&id) {
                    update(&mut state.hidden_users, id, |e| {
                        if let Some(w) = event.get("w") {
                            e.insert("w".into(), w.clone());
                        }
                    });
                    outcome = P::Silenced;
                }
            }
            "S_PARTY_MEMBER_LIST" => {
                let cfg = self.settings.data_shared();
                for member in super::ui::array(&value(event, "members")) {
                    state
                        .party
                        .push(member["name"].as_str().unwrap_or("undefined").into());
                }
                if flag(&cfg, "OnlyParty") {
                    let users: Vec<_> = super::commands::ids(&state.users)
                        .into_iter()
                        .map(|id| (id, state.users[&id].clone()))
                        .collect();
                    for (id, cached) in users {
                        let name = string(&cached.lock().unwrap(), "name");
                        if !state.party.contains(&name) {
                            state.hidden_users.insert(id, cached);
                            effects.push(packet(
                                "S_DESPAWN_USER",
                                3,
                                json!({"gameId":id,"type":1}),
                            ));
                        } else if let Some(cached) = state.hidden_users.shift_remove(&id) {
                            let mut packet = cached.lock().unwrap();
                            self.appearance(&mut packet, &cfg);
                            effects.push(Effect::Cached(
                                "S_SPAWN_USER".into(),
                                self.user_version(),
                                packet.clone(),
                            ));
                        }
                    }
                }
                if flag(&cfg, "RaidAutoChange") {
                    let mode = toolbox_plugin::js_number::number(&cfg["Mode"]);
                    if value(event, "raid") == true {
                        if mode < 2.0 {
                            state.previous_raid = Some(cfg["Mode"].clone());
                            effects.push(Effect::Command(vec!["state".into(), "2".into()]));
                        }
                    } else if mode == 2.0 {
                        if let Some(previous) = state.previous_raid.take() {
                            effects.push(Effect::Command(vec![
                                "state".into(),
                                super::ui::string(&previous),
                            ]));
                        }
                    } else {
                        state.previous_raid = None;
                    }
                }
            }
            "S_USER_APPEARANCE_CHANGE" => {
                if !me(gid(event, "id")) && flags.show_style {
                    outcome = P::Silenced;
                }
            }
            "S_USER_CHANGE_FACE_CUSTOM" => {
                if !me(id) && flags.mute_others_voice {
                    if let Some(F::Customize(appearance)) = event.to_mut().get_mut("appearance") {
                        appearance.voice =
                            self.data.misc["InvalidVoiceId"].as_u64().unwrap_or(0) as u8;
                    }
                    outcome = P::Modified;
                }
            }
            "S_UNICAST_TRANSFORM_DATA" => {
                if id != 0 && !me(id) {
                    if flags.show_style {
                        outcome = P::Silenced;
                    } else {
                        let mut modified = false;
                        if flags.hide_guild_logos {
                            set(event.to_mut(), "guildLogo", json!(""));
                            modified = true;
                        }
                        if flags.mute_others_voice {
                            if let Some(F::Customize(appearance)) =
                                event.to_mut().get_mut("appearance")
                            {
                                appearance.voice =
                                    self.data.misc["InvalidVoiceId"].as_u64().unwrap_or(0) as u8;
                            }
                            modified = true;
                        }
                        if modified {
                            outcome = P::Modified;
                        }
                    }
                }
            }
            "S_SPAWN_NPC" => {
                let cfg = self.settings.data_shared();
                let mut cached = event.as_ref().clone();
                set(&mut cached, "spawnType", json!(1));
                set(&mut cached, "spawnScript", json!(0));
                let blocked = self.npc_blocked(&cfg, my_id, event);
                let cached = Arc::new(Mutex::new(cached));
                state.npcs.insert(id, cached.clone());
                if blocked {
                    state.hidden_npcs.insert(id, cached);
                    outcome = P::Silenced;
                }
            }
            "S_DESPAWN_NPC" => {
                state.npcs.shift_remove(&id);
                state.hidden_npcs.shift_remove(&id);
                if flags.hide_monster_death_animation && number(event, "type") == 5.0 {
                    set(event.to_mut(), "type", json!(1));
                    outcome = P::Modified;
                }
            }
            "S_NPC_LOCATION" => {
                update(&mut state.npcs, id, |e| vec_update(e, event, true));
                update(&mut state.pets, id, |e| vec_update(e, event, true));
                if state.hidden_pets.contains_key(&id) {
                    update(&mut state.hidden_pets, id, |e| vec_update(e, event, true));
                    outcome = P::Silenced;
                }
                if state.hidden_npcs.contains_key(&id) {
                    update(&mut state.hidden_npcs, id, |e| vec_update(e, event, true));
                    outcome = P::Silenced;
                }
            }
            "S_CREATURE_LIFE" => {
                for cache in [state.npcs.get(&id), state.hidden_npcs.get(&id)]
                    .into_iter()
                    .flatten()
                {
                    let mut cached = cache.lock().unwrap();
                    if let Some(loc) = event.get("loc") {
                        cached.insert("loc".into(), loc.clone());
                    }
                    set(&mut cached, "alive", value(event, "alive"));
                }
            }
            "S_CREATURE_ROTATE" => {
                update(&mut state.npcs, id, |e| {
                    if let Some(w) = event.get("w") {
                        e.insert("w".into(), w.clone());
                    }
                });
                if state.hidden_npcs.contains_key(&id) {
                    update(&mut state.hidden_npcs, id, |e| {
                        if let Some(w) = event.get("w") {
                            e.insert("w".into(), w.clone());
                        }
                    });
                    outcome = P::Silenced;
                }
            }
            "S_FEARMOVE_STAGE" | "S_FEARMOVE_END" => {
                if (!me(id) && flags.mode_eq_3)
                    || state.hidden_users.contains_key(&id)
                    || state.hidden_npcs.contains_key(&id)
                {
                    outcome = P::Silenced;
                }
            }
            "S_REQUEST_SPAWN_SERVANT" => {
                let cached = Arc::new(Mutex::new(event.as_ref().clone()));
                state.pets.insert(id, cached.clone());
                if me(gid(event, "ownerId")) {
                    if flags.hide_my_servants {
                        state.hidden_pets.insert(id, cached);
                        effects.push(Effect::HidePet(Value::Object(toolbox_plugin::game_model::packet(
                            event,
                        ))));
                    }
                } else if flags.hide_others_servants {
                    state.hidden_pets.insert(id, cached);
                    outcome = P::Silenced;
                }
            }
            "S_REQUEST_DESPAWN_SERVANT" => {
                state.pets.shift_remove(&id);
                state.hidden_pets.shift_remove(&id);
            }
            "S_QUEST_BALLOON" => {
                if flags.hide_servant_balloons && state.pets.contains_key(&gid(event, "source")) {
                    outcome = P::Silenced;
                }
            }
            "S_ABNORMALITY_BEGIN" | "S_ABNORMALITY_REFRESH" | "S_ABNORMALITY_END" => {
                if let Some(abn_id) = event.get("id").and_then(F::as_u64) {
                    if !self.data.index.important_abns.contains(&abn_id) {
                        let replaced = self.data.index.replace_abn_ids.get(&abn_id).or_else(|| {
                            if self.data.index.replace_abn_has_non_u64 {
                                let mut buf = [0u8; 10];
                                let key = if let Ok(id32) = u32::try_from(abn_id) {
                                    Cow::Borrowed(fmt_u32(id32, &mut buf))
                                } else {
                                    Cow::Owned(abn_id.to_string())
                                };
                                self.data.abnormal["ReplaceAbnIds"]
                                    .get(key.as_ref())
                                    .filter(|v| toolbox_plugin::settings::truthy(v))
                            } else {
                                None
                            }
                        });
                        if let Some(replace) = replaced {
                            set(event.to_mut(), "id", replace.clone());
                            outcome = P::Modified;
                        } else if name != "S_ABNORMALITY_END" {
                            let target = gid(event, "target");
                            if me(target) {
                                if flags.hide_own_blacklisted_abns {
                                    let cfg = self.settings.data_shared();
                                    if has_u64(&cfg["OwnAbnormalsBlacklist"], abn_id) {
                                        outcome = P::Silenced;
                                    }
                                }
                            } else if state.hidden_users.contains_key(&target)
                                || state.hidden_npcs.contains_key(&target)
                                || self.data.index.abn_no_effect_spam_id == Some(abn_id)
                            {
                                outcome = P::Silenced;
                            } else if flags.hide_all_abns && state.users.contains_key(&target) {
                                outcome = P::Silenced;
                            } else if flags.hide_blacklisted_abns || flags.hide_all_abns {
                                let listed = self.data.index.blocked_abns.contains(&abn_id) || {
                                    let cfg = self.settings.data_shared();
                                    has_u64(&cfg["AbnormalitiesBlacklist"], abn_id)
                                };
                                if listed {
                                    outcome = P::Silenced;
                                }
                            }
                        }
                    }
                } else {
                    let abnormal = value(event, "id");
                    if !has(&self.data.abnormal["ImportantAbns"], &abnormal) {
                        if let Some(replace) = self.data.abnormal["ReplaceAbnIds"]
                            .get(abnormal.to_string())
                            .filter(|value| toolbox_plugin::settings::truthy(value))
                        {
                            set(event.to_mut(), "id", replace.clone());
                            outcome = P::Modified;
                        } else if name != "S_ABNORMALITY_END" {
                            let cfg = self.settings.data_shared();
                            let target = gid(event, "target");
                            if me(target) {
                                if flags.hide_own_blacklisted_abns
                                    && has(&cfg["OwnAbnormalsBlacklist"], &abnormal)
                                {
                                    outcome = P::Silenced;
                                }
                            } else {
                                let listed = (flags.hide_blacklisted_abns || flags.hide_all_abns)
                                    && (has(&cfg["AbnormalitiesBlacklist"], &abnormal)
                                        || has(&self.data.abnormal["BlockedAbns"], &abnormal));
                                if state.hidden_users.contains_key(&target)
                                    || state.hidden_npcs.contains_key(&target)
                                    || super::ui::strict(
                                        &abnormal,
                                        &self.data.abnormal["AbnNoEffectInvisibleNpcSpamId"],
                                    )
                                    || (flags.hide_blacklisted_abns && listed)
                                    || (flags.hide_all_abns
                                        && (state.users.contains_key(&target) || listed))
                                {
                                    outcome = P::Silenced;
                                }
                            }
                        }
                    }
                }
            }
            "S_ACTION_STAGE" | "S_ACTION_END" => {
                if !me(id) && state.users.contains_key(&id) {
                    let hidden = flags.mode_ge_2
                        || state.hidden_users.contains_key(&id)
                        || {
                            let cfg = self.settings.data_shared();
                            let mut class_buf = [0u8; 10];
                            let class =
                                fmt_u32(number(event, "templateId") as u32 % 100, &mut class_buf);
                            let class_cfg = &cfg["ClassesData"][class];
                            flag(class_cfg, "CD_HideBlacklistedSkills")
                                || (flags.hide_blacklisted_skills && {
                                    let mut skill_buf = [0u8; 10];
                                    let base =
                                        fmt_u32(skill_id(event) / 10000, &mut skill_buf);
                                    has_str(&class_cfg["CD_SkillsBlacklist"], base)
                                })
                        };
                    if hidden {
                        effects.push(location(event));
                    }
                    if state.hidden_npcs.contains_key(&id) {
                        update(&mut state.hidden_npcs, id, |e| vec_update(e, event, false));
                        if name == "S_ACTION_STAGE" {
                            outcome = P::Silenced;
                        }
                    }
                    if hidden && name == "S_ACTION_STAGE" {
                        outcome = P::Silenced;
                    }
                }
            }
            "S_START_USER_PROJECTILE" | "S_SPAWN_PROJECTILE" => {
                let npc = matches!(event.get("skill"),Some(F::SkillId(skill))if skill.npc);
                let skill_u64 = u64::from(skill_id(event));
                if !(name == "S_SPAWN_PROJECTILE" && npc)
                    && self.data.index.smoke_bomb_id != Some(skill_u64)
                    && !(flags.pvp_traps && self.data.index.traps_ids.contains(&skill_u64))
                {
                    let blacklisted = (flags.hide_blacklisted_projectiles
                        || flags.hide_all_projectiles)
                        && {
                            let cfg = self.settings.data_shared();
                            has_u64(&cfg["ProjectilesBlacklist"], skill_u64)
                        };
                    if blacklisted
                        || (!me(id)
                            && state.users.contains_key(&id)
                            && (state.hidden_users.contains_key(&id)
                                || flags.mode_ge_2
                                || flags.hide_all_projectiles))
                    {
                        outcome = P::Silenced;
                    }
                }
            }
            "S_PLAYER_CHANGE_MP" => {
                if flags.hide_mp_numbers
                    && me(gid(event, "target"))
                    && number(event, "type") != 0.0
                {
                    set(event.to_mut(), "type", json!(0));
                    outcome = P::Modified;
                }
            }
            "S_CREATURE_CHANGE_HP" => {
                if flags.hide_hp_numbers
                    && me(gid(event, "target"))
                    && number(event, "type") != 10.0
                {
                    set(event.to_mut(), "type", json!(10));
                    outcome = P::Modified;
                }
            }
            "S_EACH_SKILL_RESULT" => {
                let own = me(gid(event, "source")) || me(gid(event, "owner"));
                let other = !me(gid(event, "target"))
                    && !own
                    && (state.users.contains_key(&gid(event, "owner"))
                        || state.users.contains_key(&gid(event, "source")));
                if (flags.hit_me && own) || (flags.hit_other && other) {
                    zero_skill(event.to_mut());
                    outcome = P::Modified;
                }
                if flags.hit_damage {
                    let zone = match event.get("skill") {
                        Some(F::SkillId(skill)) => skill.hunting_zone_id as u64,
                        _ => 0,
                    };
                    let is_user_npc = self.data.index.user_npcs_hz_id == Some(zone)
                        && event
                            .get("templateId")
                            .and_then(F::as_u64)
                            .is_some_and(|t| self.data.index.user_npcs.contains(&t));
                    if own || me(gid(event, "target")) || is_user_npc {
                        set(event.to_mut(), "value", json!(0));
                        outcome = P::Modified;
                    }
                }
                if flags.hit_all {
                    let ev = event.to_mut();
                    zero_skill(ev);
                    set(ev, "value", json!(0));
                    outcome = P::Modified;
                }
            }
            "S_ITEM_EXPLOSION_RESULT" => {
                if flags.mode_ge_2
                    || (me(id) && flags.hit_me)
                    || (!me(id) && flags.hit_other)
                    || flags.hit_all
                    || state.hidden_users.contains_key(&id)
                {
                    let skip = state.users.contains_key(&id)
                        && flags.hide_blacklisted_drop
                        && {
                            let cfg = self.settings.data_shared();
                            super::ui::array(&cfg["DropBlacklist"]).iter().any(|item| {
                                item.as_u64()
                                    .is_some_and(|m| self.data.index.mote_ids.contains(&m))
                                    || has(&self.data.spawns["MoteIds"], item)
                            })
                        };
                    if !skip {
                        for game_id in super::ui::array(&value(event, "items")) {
                            effects.push(packet(
                                "S_DESPAWN_DROPITEM",
                                4,
                                json!({"gameId":game_id}),
                            ));
                        }
                    }
                    outcome = P::Silenced;
                }
            }
            "S_SPAWN_DROPITEM" => {
                if !me(gid(event, "source")) {
                    let blacklisted = flags.hide_blacklisted_drop && {
                        let cfg = self.settings.data_shared();
                        match event.get("item").and_then(F::as_u64) {
                            Some(item) => has_u64(&cfg["DropBlacklist"], item),
                            None => has(&cfg["DropBlacklist"], &value(event, "item")),
                        }
                    };
                    if blacklisted {
                        outcome = P::Silenced;
                    } else if flags.mode_ge_2 {
                        set(event.to_mut(), "explode", json!(0));
                        outcome = P::Modified;
                    }
                }
            }
            "S_FONT_SWAP_INFO" => {
                if flags.hit_damage || flags.hit_all {
                    outcome = P::Silenced;
                }
            }
            "S_SPAWN_EVENT_SEED" => {
                if state.hidden_users.contains_key(&gid(event, "owner")) {
                    state
                        .seeds
                        .insert(id, Arc::new(Mutex::new(event.as_ref().clone())));
                    outcome = P::Silenced;
                }
            }
            "S_UPDATE_EVENT_SEED_STATE" | "S_RESULT_EVENT_SEED" => {
                if state.seeds.contains_key(&id) {
                    outcome = P::Silenced;
                }
            }
            "S_DESPAWN_EVENT_SEED" => {
                if state.seeds.shift_remove(&id).is_some() {
                    outcome = P::Silenced;
                }
            }
            "S_FIELD_EVENT_ON_ENTER" => {
                let cfg = self.settings.data_shared();
                if flag(&cfg, "GuardianAutoChange") && toolbox_plugin::js_number::number(&cfg["Mode"]) < 2.0
                {
                    state.previous_guardian = Some(cfg["Mode"].clone());
                    effects.push(Effect::Command(vec!["state".into(), "2".into()]));
                }
            }
            "S_FIELD_EVENT_ON_LEAVE" => {
                let cfg = self.settings.data_shared();
                if flag(&cfg, "GuardianAutoChange") {
                    if super::ui::strict(&cfg["Mode"], &json!(2)) {
                        if let Some(previous) = state.previous_guardian.take() {
                            effects.push(Effect::Command(vec![
                                "state".into(),
                                super::ui::string(&previous),
                            ]));
                        }
                    } else {
                        state.previous_guardian = None;
                    }
                }
            }
            _ => anyhow::bail!("Missing native FPS packet handler {name}"),
        }
        drop(state);
        Ok((outcome, effects))
    }
}
pub(super) fn install(
    engine: &Arc<Engine>,
    runtime: &mut Runtime,
    owner: &Owner,
    dispatch: &mut Dispatch,
) -> Result<()> {
    let user = engine.user_version();
    let drop_version = if engine.major >= 99 { 9 } else { 8 };
    let pairs = [
        ("S_LOGIN", 14),
        ("S_MOUNT_VEHICLE", 2),
        ("S_UNMOUNT_VEHICLE", 2),
        ("C_SET_VISIBLE_RANGE", 1),
        ("S_START_ACTION_SCRIPT", 3),
        ("S_UPDATE_ACHIEVEMENT_PROGRESS", 1),
        ("S_ITEM_CUSTOM_STRING", 2),
        ("S_SOCIAL", 1),
        ("S_GUILD_NAME", 2),
        ("S_APPLY_TITLE", 3),
        ("S_SPAWN_USER", user),
        ("S_DESPAWN_USER", 3),
        ("S_USER_LOCATION", 5),
        ("S_USER_STATUS", 3),
        ("S_DEAD_LOCATION", 2),
        ("S_USER_MOVETYPE", 1),
        ("S_PARTY_MEMBER_LIST", 7),
        ("S_USER_APPEARANCE_CHANGE", 1),
        ("S_USER_CHANGE_FACE_CUSTOM", 2),
        ("S_USER_EXTERNAL_CHANGE", 7),
        ("S_UNICAST_TRANSFORM_DATA", 6),
        ("S_SPAWN_NPC", 11),
        ("S_DESPAWN_NPC", 3),
        ("S_NPC_LOCATION", 3),
        ("S_CREATURE_LIFE", 3),
        ("S_CREATURE_ROTATE", 2),
        ("S_FEARMOVE_STAGE", 2),
        ("S_FEARMOVE_END", 2),
        ("S_REQUEST_SPAWN_SERVANT", 4),
        ("S_REQUEST_DESPAWN_SERVANT", 1),
        ("S_QUEST_BALLOON", 1),
        ("S_ABNORMALITY_BEGIN", 3),
        ("S_ABNORMALITY_REFRESH", 1),
        ("S_ABNORMALITY_END", 1),
        ("S_ACTION_STAGE", 9),
        ("S_ACTION_END", 5),
        ("S_SPAWN_PROJECTILE", 5),
        ("S_START_USER_PROJECTILE", 9),
        ("S_PLAYER_CHANGE_MP", 1),
        ("S_CREATURE_CHANGE_HP", 6),
        ("S_ITEM_EXPLOSION_RESULT", 2),
        ("S_EACH_SKILL_RESULT", 14),
        ("S_SPAWN_DROPITEM", drop_version),
        ("S_SPAWN_EVENT_SEED", 2),
        ("S_UPDATE_EVENT_SEED_STATE", 4),
        ("S_RESULT_EVENT_SEED", 2),
        ("S_DESPAWN_EVENT_SEED", 1),
    ];
    for (name, version) in pairs {
        let engine = engine.clone();
        let early = matches!(
            name,
            "S_LOGIN"
                | "C_SET_VISIBLE_RANGE"
                | "S_DESPAWN_USER"
                | "S_DEAD_LOCATION"
                | "S_PARTY_MEMBER_LIST"
                | "S_CREATURE_LIFE"
        );
        let any = matches!(
            name,
            "S_UPDATE_ACHIEVEMENT_PROGRESS"
                | "S_ABNORMALITY_BEGIN"
                | "S_ABNORMALITY_REFRESH"
                | "S_ABNORMALITY_END"
                | "S_SPAWN_EVENT_SEED"
                | "S_UPDATE_EVENT_SEED_STATE"
                | "S_RESULT_EVENT_SEED"
                | "S_DESPAWN_EVENT_SEED"
        );
        if matches!(
            name,
            "S_ABNORMALITY_BEGIN"
                | "S_ABNORMALITY_REFRESH"
                | "S_ABNORMALITY_END"
                | "S_ACTION_STAGE"
                | "S_ACTION_END"
                | "S_PLAYER_CHANGE_MP"
                | "S_CREATURE_CHANGE_HP"
                | "S_EACH_SKILL_RESULT"
        ) {
            let layout = dispatch.flat_layout(name, Some(version)).ok().flatten();
            let f_game_id = layout.as_ref().and_then(|l| l.field("gameId"));
            let f_id = layout.as_ref().and_then(|l| l.field("id"));
            let f_target = layout.as_ref().and_then(|l| l.field("target"));
            let f_type = layout.as_ref().and_then(|l| l.field("type"));
            let f_source = layout.as_ref().and_then(|l| l.field("source"));
            let f_owner = layout.as_ref().and_then(|l| l.field("owner"));
            let f_template_id = layout.as_ref().and_then(|l| l.field("templateId"));
            runtime.hook_lazy_cow(
                owner,
                dispatch,
                name,
                version,
                HookOptions {
                    order: if early { 0.0 } else { 100010.0 },
                    filter: HookFilter {
                        fake: if any { None } else { Some(false) },
                        ..Default::default()
                    },
                    once: false,
                },
                move |dispatch, view, _, _| {
                    let flags = engine.flags();
                    if let Some(reader) = view.flat() {
                        match name {
                            "S_PLAYER_CHANGE_MP" => {
                                if !flags.hide_mp_numbers {
                                    return CowHookOutcome::Pass;
                                }
                                if let (Some(ft), Some(fk)) = (f_target, f_type) {
                                    if reader.read_f64(fk).unwrap_or(f64::NAN) == 0.0 {
                                        return CowHookOutcome::Pass;
                                    }
                                    let target = reader.read_u64(ft).unwrap_or(0);
                                    if engine.state.lock().unwrap().me != Some(target) {
                                        return CowHookOutcome::Pass;
                                    }
                                }
                            }
                            "S_CREATURE_CHANGE_HP" => {
                                if !flags.hide_hp_numbers {
                                    return CowHookOutcome::Pass;
                                }
                                if let (Some(ft), Some(fk)) = (f_target, f_type) {
                                    if reader.read_f64(fk).unwrap_or(f64::NAN) == 10.0 {
                                        return CowHookOutcome::Pass;
                                    }
                                    let target = reader.read_u64(ft).unwrap_or(0);
                                    if engine.state.lock().unwrap().me != Some(target) {
                                        return CowHookOutcome::Pass;
                                    }
                                }
                            }
                            "S_EACH_SKILL_RESULT" => {
                                if !flags.hit_me
                                    && !flags.hit_other
                                    && !flags.hit_damage
                                    && !flags.hit_all
                                {
                                    return CowHookOutcome::Pass;
                                }
                                if !flags.hit_all {
                                    if let (Some(fs), Some(fo), Some(ft)) =
                                        (f_source, f_owner, f_target)
                                    {
                                        let src = reader.read_u64(fs).unwrap_or(0);
                                        let own_id = reader.read_u64(fo).unwrap_or(0);
                                        let tgt = reader.read_u64(ft).unwrap_or(0);
                                        let state = engine.state.lock().unwrap();
                                        let my_id = state.me;
                                        let own = my_id == Some(src) || my_id == Some(own_id);
                                        let other = my_id != Some(tgt)
                                            && !own
                                            && (state.users.contains_key(&own_id)
                                                || state.users.contains_key(&src));
                                        let may_hit_damage = flags.hit_damage
                                            && (own
                                                || my_id == Some(tgt)
                                                || f_template_id.is_none_or(|ftpl| {
                                                    let tpl = reader.read_u64(ftpl).unwrap_or(0);
                                                    engine
                                                        .data
                                                        .index
                                                        .user_npcs
                                                        .contains(&tpl)
                                                }));
                                        if !(flags.hit_me && own)
                                            && !(flags.hit_other && other)
                                            && !may_hit_damage
                                        {
                                            return CowHookOutcome::Pass;
                                        }
                                    }
                                }
                            }
                            "S_ACTION_STAGE" | "S_ACTION_END" => {
                                if let Some(fg) = f_game_id {
                                    let id = reader.read_u64(fg).unwrap_or(0);
                                    let state = engine.state.lock().unwrap();
                                    if state.me == Some(id) || !state.users.contains_key(&id) {
                                        return CowHookOutcome::Pass;
                                    }
                                }
                            }
                            "S_ABNORMALITY_BEGIN"
                            | "S_ABNORMALITY_REFRESH"
                            | "S_ABNORMALITY_END" => {
                                if let (Some(fi), Some(ft)) = (f_id, f_target) {
                                    let abn_id = reader.read_u64(fi).unwrap_or(0);
                                    let is_begin = name == "S_ABNORMALITY_BEGIN";
                                    let needs_replace = engine
                                        .data
                                        .index
                                        .replace_abn_ids
                                        .contains_key(&abn_id)
                                        || engine.data.index.replace_abn_has_non_u64;
                                    let important =
                                        engine.data.index.important_abns.contains(&abn_id);
                                    let target = reader.read_u64(ft).unwrap_or(0);
                                    let state = engine.state.lock().unwrap();
                                    if !(is_begin && state.abnormal_debug) {
                                        if important {
                                            return CowHookOutcome::Pass;
                                        }
                                        if !needs_replace {
                                            if name == "S_ABNORMALITY_END" {
                                                return CowHookOutcome::Pass;
                                            }
                                            if state.me == Some(target) {
                                                drop(state);
                                                if !flags.hide_own_blacklisted_abns {
                                                    return CowHookOutcome::Pass;
                                                }
                                                let cfg = engine.settings.data_shared();
                                                return if has_u64(
                                                    &cfg["OwnAbnormalsBlacklist"],
                                                    abn_id,
                                                ) {
                                                    CowHookOutcome::Silenced
                                                } else {
                                                    CowHookOutcome::Pass
                                                };
                                            }
                                            if state.hidden_users.contains_key(&target)
                                                || state.hidden_npcs.contains_key(&target)
                                                || engine.data.index.abn_no_effect_spam_id
                                                    == Some(abn_id)
                                                || (flags.hide_all_abns
                                                    && state.users.contains_key(&target))
                                            {
                                                return CowHookOutcome::Silenced;
                                            }
                                            drop(state);
                                            if !flags.hide_blacklisted_abns && !flags.hide_all_abns
                                            {
                                                return CowHookOutcome::Pass;
                                            }
                                            if engine.data.index.blocked_abns.contains(&abn_id) {
                                                return CowHookOutcome::Silenced;
                                            }
                                            let cfg = engine.settings.data_shared();
                                            return if has_u64(
                                                &cfg["AbnormalitiesBlacklist"],
                                                abn_id,
                                            ) {
                                                CowHookOutcome::Silenced
                                            } else {
                                                CowHookOutcome::Pass
                                            };
                                        }
                                    }
                                }
                            }
                            _ => {}
                        }
                    }
                    let Ok(event) = view.parsed(dispatch) else {
                        return CowHookOutcome::Pass;
                    };
                    let mut cow = Cow::Borrowed(event);
                    match engine
                        .packet(name, &mut cow, false)
                        .and_then(|(outcome, effects)| {
                            engine.run(dispatch, effects)?;
                            Ok(outcome)
                        }) {
                        Ok(P::Modified) => CowHookOutcome::Modified(cow.into_owned()),
                        Ok(P::Silenced) => CowHookOutcome::Silenced,
                        Ok(P::Pass) => CowHookOutcome::Pass,
                        Err(error) => {
                            engine
                                .runtime
                                .record_error(format!("FPS {name}: {error:#}"));
                            CowHookOutcome::Pass
                        }
                    }
                },
            )?;
            continue;
        }
        runtime.hook_parsed_cow(
            owner,
            dispatch,
            name,
            version,
            HookOptions {
                order: if early { 0.0 } else { 100010.0 },
                filter: HookFilter {
                    fake: if any { None } else { Some(false) },
                    ..Default::default()
                },
                once: false,
            },
            move |dispatch, event, _, _| {
                let mut cow = Cow::Borrowed(event);
                match engine
                    .packet(name, &mut cow, false)
                    .and_then(|(outcome, effects)| {
                        engine.run(dispatch, effects)?;
                        Ok(outcome)
                    }) {
                    Ok(P::Modified) => CowHookOutcome::Modified(cow.into_owned()),
                    Ok(P::Silenced) => CowHookOutcome::Silenced,
                    Ok(P::Pass) => CowHookOutcome::Pass,
                    Err(error) => {
                        engine
                            .runtime
                            .record_error(format!("FPS {name}: {error:#}"));
                        CowHookOutcome::Pass
                    }
                }
            },
        )?;
    }
    let state = engine.clone();
    runtime.hook_lazy_cow(
        owner,
        dispatch,
        "S_SPAWN_USER",
        user,
        HookOptions {
            order: 100010.0,
            filter: HookFilter {
                fake: None,
                ..Default::default()
            },
            once: false,
        },
        move |dispatch, view, _, _| {
            let flags = state.flags();
            if !flags.show_style && !flags.hide_guild_logos && !flags.mute_others_voice {
                return CowHookOutcome::Pass;
            }
            let Ok(event) = view.parsed(dispatch) else {
                return CowHookOutcome::Pass;
            };
            let cfg = state.settings.data_shared();
            let mut owned = event.clone();
            if state.appearance(&mut owned, &cfg) {
                CowHookOutcome::Modified(owned)
            } else {
                CowHookOutcome::Pass
            }
        },
    )?;
    for name in [
        "S_LOAD_TOPO",
        "S_LEAVE_PARTY",
        "S_LOADING_SCREEN_CONTROL_INFO",
        "S_IMAGE_DATA",
        "S_FONT_SWAP_INFO",
        "S_FIELD_EVENT_ON_ENTER",
        "S_FIELD_EVENT_ON_LEAVE",
    ] {
        let engine = engine.clone();
        let options = HookOptions {
            order: if matches!(
                name,
                "S_LOAD_TOPO"
                    | "S_LEAVE_PARTY"
                    | "S_FIELD_EVENT_ON_ENTER"
                    | "S_FIELD_EVENT_ON_LEAVE"
            ) {
                0.0
            } else {
                100010.0
            },
            filter: HookFilter {
                fake: if name == "S_FONT_SWAP_INFO" {
                    None
                } else {
                    Some(false)
                },
                ..Default::default()
            },
            once: false,
        };
        runtime.hook_raw(
            owner,
            dispatch,
            name,
            options,
            move |dispatch, _, _, _, _, _| {
                let mut empty = Cow::Owned(Packet::new());
                match engine
                    .packet(name, &mut empty, false)
                    .and_then(|(outcome, effects)| {
                        engine.run(dispatch, effects)?;
                        Ok(outcome)
                    }) {
                    Ok(P::Silenced) => RawHookOutcome::Silenced,
                    Ok(_) => RawHookOutcome::Pass,
                    Err(error) => {
                        engine
                            .runtime
                            .record_error(format!("FPS {name}: {error:#}"));
                        RawHookOutcome::Pass
                    }
                }
            },
        )?;
    }
    Ok(())
}
