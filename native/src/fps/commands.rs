use super::engine::*;
use anyhow::{Context, Result};
use serde_json::{json, Value};
use std::sync::{atomic::Ordering, Arc};
use toolbox_core::Dispatch;
pub(super) fn ids(map: &indexmap::IndexMap<u64, Cached>) -> Vec<u64> {
    let mut keys: Vec<_> = map.keys().copied().collect();
    keys.sort_by(
        |a, b| match (*a < u64::from(u32::MAX), *b < u64::from(u32::MAX)) {
            (true, true) => a.cmp(b),
            (true, false) => std::cmp::Ordering::Less,
            (false, true) => std::cmp::Ordering::Greater,
            _ => std::cmp::Ordering::Equal,
        },
    );
    keys
}
fn remove(values: &mut Value, key: &str) {
    if let Some(values) = values.as_array_mut() {
        let mut at = 0;
        while at < values.len() {
            if values[at]
                .as_str()
                .is_some_and(|value| value.to_lowercase() == key.to_lowercase())
            {
                values.remove(at);
            }
            at += 1;
        }
    }
}
impl Engine {
    fn change(&self, callback: impl FnOnce(&mut Value)) -> Result<()> {
        self.settings.mutate(false, |cfg| {
            callback(cfg);
            Ok(())
        })?;
        self.chat_changes.fetch_add(1, Ordering::Relaxed);
        Ok(())
    }
    fn toggle(&self, key: &str) -> Result<bool> {
        let enabled = self.settings.toggle(key, false)?;
        self.chat_changes.fetch_add(1, Ordering::Relaxed);
        Ok(enabled)
    }
    fn status(&self, enabled: bool, on: &str, off: &str) -> String {
        format!(
            "<font color=\"{}\">{}</font>",
            self.color(if enabled { "GrnC" } else { "RedC" }),
            if enabled { on } else { off }
        )
    }
    pub(super) fn hide_player(self: &Arc<Self>, dispatch: &mut Dispatch, name: &str) -> Result<()> {
        let effect = {
            let mut state = self.state.lock().unwrap();
            let found = ids(&state.users).into_iter().find(|id| {
                string(&state.users[id].lock().unwrap(), "name").to_lowercase()
                    == name.to_lowercase()
            });
            found.map(|id| {
                let cache = state.users[&id].clone();
                state.hidden_users.insert(id, cache);
                Effect::Packet("S_DESPAWN_USER".into(), 3, json!({"gameId":id,"type":1}))
            })
        };
        if let Some(effect) = effect {
            self.run(dispatch, vec![effect])?;
        }
        Ok(())
    }
    pub(super) fn show_player(self: &Arc<Self>, dispatch: &mut Dispatch, name: &str) -> Result<()> {
        let cfg = self.settings.data_shared();
        let effect = {
            let mut state = self.state.lock().unwrap();
            let found = ids(&state.hidden_users).into_iter().find(|id| {
                string(&state.hidden_users[id].lock().unwrap(), "name").to_lowercase()
                    == name.to_lowercase()
            });
            found.map(|id| {
                let cache = state.hidden_users.shift_remove(&id).unwrap();
                let mut event = cache.lock().unwrap();
                self.appearance(&mut event, &cfg);
                Effect::Cached("S_SPAWN_USER".into(), self.user_version(), event.clone())
            })
        };
        if let Some(effect) = effect {
            self.run(dispatch, vec![effect])?;
        }
        Ok(())
    }
    pub(super) fn players(self: &Arc<Self>, dispatch: &mut Dispatch, hide: bool) -> Result<()> {
        let cfg = self.settings.data_shared();
        if hide && flag(&cfg, "OnlyParty") {
            return Ok(());
        }
        let names = {
            let state = self.state.lock().unwrap();
            let map = if hide {
                &state.users
            } else {
                &state.hidden_users
            };
            ids(map)
                .into_iter()
                .map(|id| string(&map[&id].lock().unwrap(), "name"))
                .collect::<Vec<_>>()
        };
        for name in names {
            if hide {
                self.hide_player(dispatch, &name)?;
            } else {
                self.show_player(dispatch, &name)?;
            }
        }
        Ok(())
    }
    fn one_npc(self: &Arc<Self>, dispatch: &mut Dispatch, id: u64, hide: bool) -> Result<()> {
        let effect = {
            let mut state = self.state.lock().unwrap();
            if hide {
                let cache = state
                    .npcs
                    .get(&id)
                    .cloned()
                    .context("FPS NPC cache is unavailable")?;
                {
                    let mut event = cache.lock().unwrap();
                    set(&mut event, "spawnType", json!(1));
                    set(&mut event, "spawnScript", json!(0));
                }
                let loc = position(&cache.lock().unwrap(), "loc");
                state.hidden_npcs.insert(id, cache);
                Effect::Packet(
                    "S_DESPAWN_NPC".into(),
                    3,
                    json!({"gameId":id,"loc":loc,"type":1,"unk":0}),
                )
            } else {
                let cache = state
                    .hidden_npcs
                    .shift_remove(&id)
                    .context("FPS hidden NPC cache is unavailable")?;
                let event = cache.lock().unwrap().clone();
                Effect::Cached("S_SPAWN_NPC".into(), 11, event)
            }
        };
        self.run(dispatch, vec![effect])
    }
    fn npc_type(
        self: &Arc<Self>,
        dispatch: &mut Dispatch,
        zone: f64,
        template: f64,
        hide: bool,
    ) -> Result<()> {
        let found = {
            let state = self.state.lock().unwrap();
            let map = if hide {
                &state.npcs
            } else {
                &state.hidden_npcs
            };
            ids(map).into_iter().find(|id| {
                let event = map[id].lock().unwrap();
                number(&event, "huntingZoneId") == zone && number(&event, "templateId") == template
            })
        };
        if let Some(id) = found {
            self.one_npc(dispatch, id, hide)?;
        }
        Ok(())
    }
    pub(super) fn npcs(
        self: &Arc<Self>,
        dispatch: &mut Dispatch,
        kind: &str,
        whose: &str,
        hide: bool,
    ) -> Result<()> {
        let cfg = self.settings.data_shared();
        if kind == "pet" {
            // Only the pets being changed. Marking your own pet as hidden along
            // with the others would stop it from moving.
            let entries = {
                let mut state = self.state.lock().unwrap();
                let map = if hide {
                    &state.pets
                } else {
                    &state.hidden_pets
                };
                let entries = ids(map)
                    .into_iter()
                    .map(|id| (id, map[&id].clone()))
                    .filter(|(_, cache)| {
                        let owner = gid(&cache.lock().unwrap(), "ownerId");
                        (state.me == Some(owner)) == (whose == "own")
                    })
                    .collect::<Vec<_>>();
                for (id, cache) in &entries {
                    if hide {
                        state.hidden_pets.insert(*id, cache.clone());
                    } else {
                        state.hidden_pets.shift_remove(id);
                    }
                }
                entries
            };
            for (_, cache) in entries {
                let event = cache.lock().unwrap().clone();
                let own = self.me(gid(&event, "ownerId"));
                if own && whose == "own" {
                    self.pet_location(
                        dispatch,
                        &Value::Object(crate::game_model::packet(&event)),
                        if hide { -100.0 } else { 0.0 },
                    )?;
                } else if !own && whose == "others" {
                    if hide {
                        crate::packet::send(
                            dispatch,
                            "S_REQUEST_DESPAWN_SERVANT",
                            1,
                            json!({"gameId":value(&event,"gameId"),"despawnType":1}),
                        )?;
                    } else {
                        dispatch.write_message(
                            false,
                            "S_REQUEST_SPAWN_SERVANT",
                            Some(4),
                            &event,
                        )?;
                    }
                }
            }
            return Ok(());
        }
        // Preserve the source's own-only ShowNpcs condition. Existing other
        // summons stay hidden until a new spawn, while new spawns use the flag.
        if !hide && kind == "others" {
            return Ok(());
        }
        let entries = {
            let state = self.state.lock().unwrap();
            let map = if hide {
                &state.npcs
            } else {
                &state.hidden_npcs
            };
            ids(map)
                .into_iter()
                .map(|id| (id, map[&id].clone()))
                .collect::<Vec<_>>()
        };
        for (id, cache) in entries {
            let event = cache.lock().unwrap().clone();
            if kind == "bl" {
                for listed in super::ui::array(&cfg["NpcsBlacklist"]) {
                    if number(&event, "huntingZoneId") == crate::js_number::number(&listed["zone"])
                        && number(&event, "templateId")
                            == crate::js_number::number(&listed["templateId"])
                    {
                        self.one_npc(dispatch, id, hide)?;
                    }
                }
            } else if ((kind == "own" && self.me(gid(&event, "owner")))
                || (hide && kind == "others" && !self.me(gid(&event, "owner"))))
                && has(&self.data.spawns["UserNpcs"], &value(&event, "templateId"))
                && super::ui::strict(
                    &value(&event, "huntingZoneId"),
                    &self.data.spawns["UserNpcsHzId"],
                )
            {
                self.one_npc(dispatch, id, hide)?;
            }
        }
        Ok(())
    }
    /// Show and hide what is already on screen so it matches the settings.
    /// Used when they changed somewhere other than this game's chat commands.
    pub(super) fn apply_settings(
        self: &Arc<Self>,
        dispatch: &mut Dispatch,
        prev: &Value,
        next: &Value,
    ) -> Result<()> {
        let changed = |key: &str| flag(prev, key) != flag(next, key);
        let mut effects = vec![];
        let shown_npcs = {
            let mut state = self.state.lock().unwrap();
            if changed("RaidAutoChange") && !flag(next, "GuardianAutoChange") {
                state.previous_raid = None;
            }
            if changed("GuardianAutoChange") && !flag(next, "GuardianAutoChange") {
                state.previous_guardian = None;
            }
            for id in ids(&state.users) {
                let cached = state.users[&id].clone();
                let mut event = cached.lock().unwrap();
                let name = string(&event, "name");
                let hide = super::packets::user_blocked(next, &state.party, &event, &name);
                if hide == state.hidden_users.contains_key(&id) {
                    continue;
                }
                if hide {
                    state.hidden_users.insert(id, cached.clone());
                    effects.push(Effect::Packet(
                        "S_DESPAWN_USER".into(),
                        3,
                        json!({"gameId":id,"type":1}),
                    ));
                } else {
                    state.hidden_users.shift_remove(&id);
                    self.appearance(&mut event, next);
                    effects.push(Effect::Cached(
                        "S_SPAWN_USER".into(),
                        self.user_version(),
                        event.clone(),
                    ));
                }
            }
            ids(&state.npcs)
                .into_iter()
                .filter_map(|id| {
                    let hide =
                        self.npc_blocked(next, state.me, &state.npcs[&id].lock().unwrap());
                    (hide != state.hidden_npcs.contains_key(&id)).then_some((id, hide))
                })
                .collect::<Vec<_>>()
        };
        self.run(dispatch, effects)?;
        for (id, hide) in shown_npcs {
            self.one_npc(dispatch, id, hide)?;
        }
        for (key, whose) in [("HideMyServants", "own"), ("HideOthersServants", "others")] {
            if changed(key) {
                self.npcs(dispatch, "pet", whose, flag(next, key))?;
            }
        }
        if ["ShowStyle", "Hideguildlogos", "MuteOthersVoice"].into_iter().any(changed) {
            self.reload_players(dispatch)?;
        }
        Ok(())
    }
    /// Ask the server for everyone nearby again so their look is rebuilt. Waits
    /// its turn if that is already happening. Until the game has said how far it
    /// sees there is nothing to go back to, so new looks wait for new players.
    fn reload_players(self: &Arc<Self>, dispatch: &mut Dispatch) -> Result<()> {
        {
            let mut state = self.state.lock().unwrap();
            if state.me.is_none() || crate::js_number::number(&state.range) <= 0.0 {
                return Ok(());
            }
            if state.switch {
                state.reload_again = true;
                return Ok(());
            }
        }
        self.refresh(dispatch)
    }
    pub(super) fn refresh(self: &Arc<Self>, dispatch: &mut Dispatch) -> Result<()> {
        crate::packet::send(dispatch, "C_SET_VISIBLE_RANGE", 1, json!({"range":0}))?;
        self.state.lock().unwrap().switch = true;
        let weak = Arc::downgrade(self);
        self.runtime
            .clone()
            .timer(&self.owner, 1500, None, move |_, dispatch, _| {
                if let Some(engine) = weak.upgrade() {
                    let range = engine.state.lock().unwrap().range.clone();
                    crate::packet::send(
                        dispatch,
                        "C_SET_VISIBLE_RANGE",
                        1,
                        json!({"range":range}),
                    )?;
                }
                Ok(())
            })?;
        let weak = Arc::downgrade(self);
        self.runtime
            .clone()
            .timer(&self.owner, 2800, None, move |_, dispatch, _| {
                if let Some(engine) = weak.upgrade() {
                    let again = {
                        let mut state = engine.state.lock().unwrap();
                        state.switch = false;
                        std::mem::take(&mut state.reload_again)
                    };
                    if again {
                        engine.reload_players(dispatch)?;
                    }
                }
                Ok(())
            })?;
        Ok(())
    }
    pub(super) fn command(
        self: &Arc<Self>,
        dispatch: &mut Dispatch,
        args: &[String],
    ) -> Result<()> {
        let args: Vec<_> = args.iter().map(|arg| arg.to_lowercase()).collect();
        let key = args.first().map(String::as_str).unwrap_or("undefined");
        let arg = args.get(1).map(String::as_str).unwrap_or("undefined");
        let arg2 = args.get(2).map(String::as_str).unwrap_or("undefined");
        let arg3 = args.get(3).map(String::as_str).unwrap_or("undefined");
        let present = |at: usize| args.get(at).is_some_and(|value| !value.is_empty());
        let cfg = self.settings.data_shared();
        let mut message = None;
        match key {
            "b" => return self.command(dispatch, &["skills".into(), "blacklist".into()]),
            "p" => return self.command(dispatch, &["party".into()]),
            "g" | "gui" => return self.gui(dispatch, arg, arg2),
            "0" | "1" | "2" | "3" => return self.command(dispatch, &["mode".into(), key.into()]),
            "m" | "mod" | "mode" | "state" => {
                let mode = match arg {
                    "0" | "off" | "zero" => Some(0),
                    "1" | "one" => Some(1),
                    "2" | "two" => Some(2),
                    "3" | "three" => Some(3),
                    _ => None,
                };
                if let Some(mode) = mode {
                    if mode == 3 {
                        self.players(dispatch, true)?;
                    } else if super::ui::strict(&cfg["Mode"], &json!(3)) {
                        self.players(dispatch, false)?;
                    }
                    self.change(|cfg| {
                        cfg["Mode"] = json!(mode);
                        cfg["HideAllAbnormalities"] = json!(mode >= 2);
                        cfg["HideAllProjectiles"] = json!(mode >= 1);
                        if !flag(cfg, "Hit_All") {
                            cfg["Hit_Other"] = json!(mode >= 1);
                        }
                        if mode == 3 {
                            cfg["OnlyParty"] = json!(false);
                        }
                    })?;
                    message = Some(format!(
                        "<font color=\"{}\">Mode {mode}</font>.",
                        self.color(["RedC", "BnzC", "SlvC", "GldC"][mode as usize])
                    ));
                } else {
                    self.message(
                        dispatch,
                        &format!(
                            "<font color=\"{}\">Invalid\" {arg}\"</font>.",
                            self.color("GryC")
                        ),
                    )?;
                    message = Some(format!(
                        "Modes: \"<font color=\"{}\">[0, 1, 2, 3]</font>.",
                        self.color("PnkC")
                    ));
                }
            }
            "hide" => {
                if !present(1) {
                    message = Some(format!(
                        "<font color=\"{}\">Invalid {arg2}</font>.",
                        self.color("GryC")
                    ));
                } else if has(&cfg["PlayersBlacklist"], &json!(arg)) {
                    message = Some(format!(
                        "Player '{arg}' <font color=\"{}\">Already hidden</font>.",
                        self.color("RedC")
                    ));
                } else if (has(&self.data.misc["PClasses"], &json!(arg))
                    && !has(&cfg["ClassesBlacklist"], &json!(arg)))
                    || (has(&self.data.misc["PRoles"], &json!(arg))
                        && !has(&cfg["RolesBlacklist"], &json!(arg)))
                {
                    let mut classes: Vec<_> = cfg["ClassesData"]
                        .as_object()
                        .context("Missing FPS classes")?
                        .iter()
                        .filter(|(_, data)| {
                            (data["name"] == arg || has(&data["role"], &json!(arg)))
                                && !flag(data, "isHidden")
                        })
                        .map(|(id, data)| (id.clone(), data.clone()))
                        .collect();
                    classes.sort_by_key(|(id, _)| id.parse::<u32>().unwrap_or(u32::MAX));
                    for (id, data) in classes {
                        self.change(|cfg| {
                            cfg["ClassesData"][&id]["isHidden"] = json!(true);
                            if data["name"] == arg {
                                cfg["ClassesBlacklist"]
                                    .as_array_mut()
                                    .unwrap()
                                    .push(json!(arg));
                            }
                            if has(&data["role"], &json!(arg)) {
                                cfg["RolesBlacklist"]
                                    .as_array_mut()
                                    .unwrap()
                                    .push(json!(arg));
                            }
                        })?;
                        let names = {
                            let state = self.state.lock().unwrap();
                            ids(&state.users)
                                .into_iter()
                                .filter_map(|id| {
                                    let event = state.users[&id].lock().unwrap();
                                    (number(&event, "templateId") % 100.0
                                        == crate::js_number::number(&data["model"]))
                                    .then(|| string(&event, "name"))
                                })
                                .collect::<Vec<_>>()
                        };
                        for name in names {
                            self.hide_player(dispatch, &name)?;
                        }
                    }
                    message = Some(format!(
                        "Class/Role {arg} <font color=\"{}\">Hidden</font>.",
                        self.color("GrnC")
                    ));
                } else if has(&cfg["ClassesBlacklist"], &json!(arg))
                    || has(&cfg["RolesBlacklist"], &json!(arg))
                {
                    message = Some(format!(
                        "Class/Role '{arg}' <font color=\"{}\">Already hidden</font>.",
                        self.color("RedC")
                    ));
                } else {
                    self.change(|cfg| {
                        cfg["PlayersBlacklist"]
                            .as_array_mut()
                            .unwrap()
                            .push(json!(arg))
                    })?;
                    self.message(
                        dispatch,
                        &format!(
                            "Player '{arg}' <font color=\"{}\">Hidden</font>.",
                            self.color("GrnC")
                        ),
                    )?;
                    self.hide_player(dispatch, arg)?;
                }
            }
            "show" => {
                if present(1) {
                    if has(&cfg["PlayersBlacklist"], &json!(arg)) {
                        self.show_player(dispatch, arg)?;
                        self.change(|cfg| remove(&mut cfg["PlayersBlacklist"], arg))?;
                        message = Some(format!(
                            "Player '{arg}' <font color=\"{}\">Shown</font>.",
                            self.color("RedC")
                        ));
                    } else if (has(&self.data.misc["PClasses"], &json!(arg))
                        && has(&cfg["ClassesBlacklist"], &json!(arg)))
                        || (has(&cfg["RolesBlacklist"], &json!(arg))
                            && has(&self.data.misc["PRoles"], &json!(arg)))
                    {
                        let mut classes: Vec<_> = cfg["ClassesData"]
                            .as_object()
                            .context("Missing FPS classes")?
                            .iter()
                            .filter(|(_, data)| {
                                data["name"] == arg || has(&data["role"], &json!(arg))
                            })
                            .map(|(id, data)| (id.clone(), data.clone()))
                            .collect();
                        classes.sort_by_key(|(id, _)| id.parse::<u32>().unwrap_or(u32::MAX));
                        for (id, data) in classes {
                            self.change(|cfg| {
                                if data["name"] == arg {
                                    remove(&mut cfg["ClassesBlacklist"], arg);
                                }
                                if has(&data["role"], &json!(arg)) {
                                    remove(&mut cfg["RolesBlacklist"], arg);
                                }
                                cfg["ClassesData"][&id]["isHidden"] = json!(false);
                            })?;
                            let names = {
                                let state = self.state.lock().unwrap();
                                ids(&state.hidden_users)
                                    .into_iter()
                                    .filter_map(|id| {
                                        let event = state.hidden_users[&id].lock().unwrap();
                                        (number(&event, "templateId") % 100.0
                                            == crate::js_number::number(&data["model"]))
                                        .then(|| string(&event, "name"))
                                    })
                                    .collect::<Vec<_>>()
                            };
                            for name in names {
                                self.show_player(dispatch, &name)?;
                            }
                        }
                        message = Some(format!(
                            "Class '{arg}' <font color=\"{}\">Shown</font>.",
                            self.color("RedC")
                        ));
                    } else {
                        message = Some(format!(
                            "Class/Role '{arg}' <font color=\"{}\">Already shown</font>.",
                            self.color("RedC")
                        ));
                    }
                }
            }
            "party" => {
                if super::ui::strict(&cfg["Mode"], &json!(3)) {
                    message = Some(format!(
                        "<font color=\"{}\">You've to disable mode 3 first</font>.",
                        self.color("RedC")
                    ));
                } else {
                    let hidden = self.toggle("OnlyParty")?;
                    if hidden {
                        let entries = {
                            let state = self.state.lock().unwrap();
                            ids(&state.users)
                                .into_iter()
                                .map(|id| {
                                    let name = string(&state.users[&id].lock().unwrap(), "name");
                                    let member = state.party.contains(&name);
                                    (name, member)
                                })
                                .collect::<Vec<_>>()
                        };
                        for (name, member) in entries {
                            if member {
                                self.show_player(dispatch, &name)?;
                            } else {
                                self.hide_player(dispatch, &name)?;
                            }
                        }
                    } else {
                        self.players(dispatch, false)?;
                    }
                    message = Some(format!(
                        "Everyone but party {}.",
                        self.status(hidden, "Hidden", "Shown")
                    ));
                }
            }
            "raid" => {
                let enabled = self.toggle("RaidAutoChange")?;
                if !flag(&cfg, "GuardianAutoChange") {
                    self.state.lock().unwrap().previous_raid = None;
                }
                message = Some(format!(
                    "Raid auto-state {}.",
                    self.status(enabled, "Enabled", "Disabled")
                ));
            }
            "guardian" => {
                let enabled = self.toggle("GuardianAutoChange")?;
                if !enabled {
                    self.state.lock().unwrap().previous_guardian = None;
                }
                message = Some(format!(
                    "Guardian auto-state {}.",
                    self.status(enabled, "Enabled", "Disabled")
                ));
            }
            "pvptraps" => {
                let enabled = self.toggle("PvpTraps")?;
                message=Some(format!("Pvp Traps are <font color=\"{}\">{}<font color=\"{}\">(affected by hide all projectiles)</font></font>.",self.color(if enabled{"GrnC"}else{"RedC"}),if enabled{"Shown"}else{"Normal"},self.color("PnkC")));
                if enabled {
                    message =
                        message.map(|message| message.replace("(affected by", "(not affected by"));
                }
            }
            "list" => {
                for (label, key) in [
                    ("players", "PlayersBlacklist"),
                    ("classes", "ClassesBlacklist"),
                    ("roles", "RolesBlacklist"),
                ] {
                    let values = super::ui::array(&cfg[key]);
                    self.message(
                        dispatch,
                        &format!(
                            "<font color=\"{}\">Hidden {label}: {}</font>.",
                            self.color("PnkC"),
                            if values.is_empty() {
                                "0".into()
                            } else {
                                values
                                    .iter()
                                    .map(super::ui::string)
                                    .collect::<Vec<_>>()
                                    .join(", ")
                            }
                        ),
                    )?;
                }
            }
            "summons" | "sums" => {
                let own = matches!(arg, "me" | "own");
                let hidden = self.toggle(if own {
                    "HideMySummons"
                } else {
                    "HideOthersSummons"
                })?;
                self.npcs(dispatch, if own { "own" } else { "others" }, "", hidden)?;
                message = Some(format!(
                    "{} summoned NPCs are {}.",
                    if own { "Own" } else { "Others" },
                    self.status(hidden, "Hidden", "Shown")
                ));
            }
            "skills" | "skill" => {
                if arg == "blacklist" {
                    message = Some(format!(
                        "Blacklisted skills {}.",
                        self.status(self.toggle("HideBlacklistedSkills")?, "Hidden", "Shown")
                    ));
                } else if arg == "class" {
                    let found = cfg["ClassesData"].as_object().and_then(|classes| {
                        classes
                            .iter()
                            .find(|(_, data)| data["name"] == arg2)
                            .map(|(id, _)| id.clone())
                    });
                    if let Some(id) = found {
                        let numeric = crate::js_number::number_string(arg3);
                        if present(3) && !numeric.is_nan() && numeric < 50.0 {
                            let existed =
                                has(&cfg["ClassesData"][&id]["CD_SkillsBlacklist"], &json!(arg3));
                            self.change(|cfg| {
                                let list = cfg["ClassesData"][&id]["CD_SkillsBlacklist"]
                                    .as_array_mut()
                                    .unwrap();
                                if existed {
                                    if let Some(at) = list.iter().position(|v| v == arg3) {
                                        list.remove(at);
                                    }
                                } else {
                                    list.push(json!(arg3));
                                }
                            })?;
                            message = Some(format!(
                                "Skill ID '{arg3}' {} for class '{arg2}'.",
                                self.status(!existed, "Hidden", "Shown")
                            ));
                        } else {
                            let hidden =
                                !flag(&cfg["ClassesData"][&id], "CD_HideBlacklistedSkills");
                            self.change(|cfg| {
                                cfg["ClassesData"][&id]["CD_HideBlacklistedSkills"] = json!(hidden)
                            })?;
                            message = Some(format!(
                                "Skills for '{arg2}' class {}.",
                                self.status(hidden, "Hidden", "Shown")
                            ));
                        }
                    } else {
                        message = Some(format!(
                            "<font color=\"{}\">Class {arg2} not found</font>.",
                            self.color("RedC")
                        ));
                    }
                }
            }
            "npcs" | "npc" => {
                if arg == "hide" && present(2) && present(3) {
                    let existed = super::ui::array(&cfg["NpcsBlacklist"])
                        .iter()
                        .any(|v| v["zone"] == arg2 && v["templateId"] == arg3);
                    if flag(&cfg, "HideBlacklistedNpcs") {
                        self.npc_type(
                            dispatch,
                            crate::js_number::number_string(arg2),
                            crate::js_number::number_string(arg3),
                            !existed,
                        )?;
                    }
                    self.change(|cfg| {
                        let list = cfg["NpcsBlacklist"].as_array_mut().unwrap();
                        if existed {
                            list.retain(|v| v["zone"] != arg2 || v["templateId"] != arg3);
                        } else {
                            list.push(json!({"zone":arg2,"templateId":arg3}));
                        }
                    })?;
                    message = Some(format!(
                        "NPC HntZone '{arg2}', TmpId '{arg3}' {}.",
                        self.status(
                            !existed,
                            "Added to the blacklist",
                            "Removed from the blacklist"
                        )
                    ));
                } else {
                    let hidden = self.toggle("HideBlacklistedNpcs")?;
                    if arg != "hide" {
                        self.npcs(dispatch, "bl", "", hidden)?;
                    }
                    message = Some(format!(
                        "Blacklisted NPCs {}.",
                        self.status(hidden, "Hidden", "Shown")
                    ));
                }
            }
            "hit" => {
                if arg != "all" && flag(&cfg, "Hit_All") {
                    message = Some(format!(
                        "<font color=\"{}\">You've to disable hit ALL first</font>.",
                        self.color("RedC")
                    ));
                } else {
                    let key = match arg {
                        "me" => Some(("Hit_Me", "Own hits effect")),
                        "other" => Some(("Hit_Other", "Players hit effect")),
                        "damage" => Some(("Hit_Damage", "Damage numbers")),
                        "all" => Some(("Hit_All", "Hit all")),
                        _ => None,
                    };
                    if let Some((key, label)) = key {
                        if arg == "all" {
                            self.change(|cfg| {
                                for key in ["Hit_Me", "Hit_Other", "Hit_Damage"] {
                                    cfg[key] = json!(false);
                                }
                            })?;
                        }
                        message = Some(format!(
                            "{label} {}.",
                            self.status(self.toggle(key)?, "Hidden", "Shown")
                        ));
                    } else {
                        message = Some(format!(
                            "<font color=\"{}\">Invalid &#40;hit&#41; '{arg}'</font>.",
                            self.color("GryC")
                        ));
                    }
                }
            }
            "abn" | "effects" | "abnormal" | "abnormalities" | "proj" | "projectile" => {
                let projectile = matches!(key, "proj" | "projectile");
                let (kind, list, toggle) = if projectile {
                    (
                        "projectile",
                        "ProjectilesBlacklist",
                        "HideBlacklistedProjectiles",
                    )
                } else {
                    (
                        "Abnormalities",
                        "AbnormalitiesBlacklist",
                        "HideBlacklistedAbnormalities",
                    )
                };
                match arg {
                    "all" => {
                        message = Some(format!(
                            "{} {}.",
                            if projectile {
                                "Projectiles"
                            } else {
                                "All Abnormalities"
                            },
                            self.status(
                                self.toggle(if projectile {
                                    "HideAllProjectiles"
                                } else {
                                    "HideAllAbnormalities"
                                })?,
                                "Hidden",
                                "Shown"
                            )
                        ))
                    }
                    "blacklist" => {
                        if present(2) && present(3) {
                            let item = crate::js_number::number_string(arg3);
                            let entry = json!(item);
                            let existed = has(&cfg[list], &entry);
                            let action = match (arg2, existed) {
                                ("add", false) => {
                                    self.change(|cfg| {
                                        cfg[list].as_array_mut().unwrap().push(entry.clone())
                                    })?;
                                    Some((
                                        true,
                                        format!("added '{}'", crate::js_number::display(item)),
                                    ))
                                }
                                ("add", true) => Some((
                                    false,
                                    format!(
                                        "can't add '{}' as it's already there",
                                        crate::js_number::display(item)
                                    ),
                                )),
                                ("remv", false) => Some((
                                    false,
                                    format!(
                                        "can't remove '{}' as it's not there",
                                        crate::js_number::display(item)
                                    ),
                                )),
                                ("remv", true) => {
                                    self.change(|cfg| {
                                        cfg[list]
                                            .as_array_mut()
                                            .unwrap()
                                            .retain(|value| !super::ui::strict(value, &entry))
                                    })?;
                                    Some((
                                        false,
                                        format!("removed '{}'", crate::js_number::display(item)),
                                    ))
                                }
                                _ => None,
                            };
                            if let Some((added, action)) = action {
                                message = Some(format!(
                                    "Blacklisted {kind} <font color=\"{}\">{action}</font>.",
                                    self.color(if added { "GrnC" } else { "RedC" })
                                ));
                            }
                        } else {
                            message = Some(format!(
                                "Blacklisted {kind} {}.",
                                self.status(self.toggle(toggle)?, "Hidden", "Shown")
                            ));
                        }
                    }
                    "log" | "debug" => {
                        let enabled = {
                            let mut state = self.state.lock().unwrap();
                            let flag = if projectile {
                                &mut state.projectile_debug
                            } else {
                                &mut state.abnormal_debug
                            };
                            *flag = !*flag;
                            *flag
                        };
                        message = Some(format!(
                            "{} debug <font color=\"{}\">{}</font>{}",
                            if projectile {
                                "Projectile"
                            } else {
                                "Abnormalities"
                            },
                            self.color(if enabled { "GrnC" } else { "RedC" }),
                            if enabled { "started" } else { "stopped" },
                            if enabled {
                                ", check your proxy console for details."
                            } else {
                                "."
                            }
                        ));
                    }
                    _ => {
                        message = Some(format!(
                            "<font color=\"{}\">Invalid &#40;{}&#41; '{arg}'</font>.",
                            self.color("GryC"),
                            if projectile {
                                "projectile"
                            } else {
                                "abnormalities"
                            }
                        ))
                    }
                }
            }
            "guildlogo" | "costume" | "style" => {
                if self.state.lock().unwrap().switch {
                    message = Some(format!(
                        "<font color=\"{}\">Try again in 3 seconds</font>.",
                        self.color("PnkC")
                    ));
                } else {
                    let enabled = self.toggle(if key == "guildlogo" {
                        "Hideguildlogos"
                    } else {
                        "ShowStyle"
                    })?;
                    self.refresh(dispatch)?;
                    message = Some(format!(
                        "{} {}.",
                        if key == "guildlogo" {
                            "Guild Logos"
                        } else {
                            "Style of NPCs & others"
                        },
                        self.status(enabled, "Hidden", "Shown")
                    ));
                }
            }
            "quicklink" => {
                let pair = match arg {
                    "mail" | "parcel" => Some(("C_REQUEST_CONTRACT", 1, json!({"type":8}))),
                    "talent" | "talents" => Some(("C_REQUEST_CONTRACT", 1, json!({"type":78}))),
                    "broker" => Some(("S_NPC_MENU_SELECT", 1, json!({"type":28}))),
                    "dress" | "dressingroom" => Some(("C_REQUEST_CONTRACT", 1, json!({"type":77}))),
                    "hat" | "hatrestyle" => Some(("C_REQUEST_CONTRACT", 1, json!({"type":91}))),
                    "lobby" => Some(("C_RETURN_TO_LOBBY", 1, json!({}))),
                    "exit" | "instantexit" => Some(("S_EXIT", 3, json!({"category":0,"code":0}))),
                    "drop" => Some(("C_LEAVE_PARTY", 1, json!({}))),
                    "disband" => Some(("C_DISMISS_PARTY", 1, json!({}))),
                    "reset" => Some(("C_RESET_ALL_DUNGEON", 1, json!({}))),
                    _ => None,
                };
                if let Some((name, version, event)) = pair {
                    crate::packet::send(dispatch, name, version, event)?;
                } else {
                    message = Some(format!(
                        "<font color=\"{}\">Invalid &#40;quicklink&#41; '{arg}'</font>.",
                        self.color("GryC")
                    ));
                }
            }
            "dropitem" | "drops" | "screenabns" | "blur" => {
                let own = matches!(key, "screenabns" | "blur");
                let (list, toggle, label) = if own {
                    (
                        "OwnAbnormalsBlacklist",
                        "HideOwnBlacklistedAbns",
                        "ScreenAbns",
                    )
                } else {
                    ("DropBlacklist", "HideBlacklistedDrop", "Drops")
                };
                if arg == "hide" && present(2) {
                    let item = json!(crate::js_number::number_string(arg2));
                    let existed = has(&cfg[list], &item);
                    self.change(|cfg| {
                        let values = cfg[list].as_array_mut().unwrap();
                        if existed {
                            values.retain(|value| !super::ui::strict(value, &item));
                        } else {
                            values.push(item.clone());
                        }
                    })?;
                    message = Some(format!(
                        "{} id '{}' {}.",
                        if own { "Abnormal" } else { "Drops" },
                        crate::js_number::display(crate::js_number::number_string(arg2)),
                        self.status(
                            !existed,
                            "Added to the blacklist",
                            "Removed from the blacklist"
                        )
                    ));
                } else {
                    let hidden = self.toggle(toggle)?;
                    let displayed = if own && arg == "hide" {
                        crate::settings::truthy(&cfg[list])
                    } else {
                        hidden
                    };
                    message = Some(format!(
                        "Blacklisted {label} {}.",
                        self.status(displayed, "Hidden", "Shown")
                    ));
                }
            }
            "pet" | "pets" | "servant" | "servants" => {
                let own = arg == "me";
                let hidden = self.toggle(if own {
                    "HideMyServants"
                } else {
                    "HideOthersServants"
                })?;
                self.npcs(dispatch, "pet", if own { "own" } else { "others" }, hidden)?;
                message = Some(format!(
                    "{} {}.",
                    if own {
                        "Own Servants are"
                    } else {
                        "Others summoned Servants are"
                    },
                    self.status(hidden, "Hidden", "Shown")
                ));
            }
            "fireworks" | "firework" | "npczoom" | "monsterdeathani" | "monstersdeathani"
            | "hpnumbers" | "mpnumbers" | "muteothers" | "petspopup" => {
                let (field, label, on, off) = match key {
                    "fireworks" | "firework" => ("HideFireworks", "Fireworks", "Hidden", "Shown"),
                    "npczoom" => ("ActionScripts", "Npc zoom-ins", "Hidden", "Shown"),
                    "monsterdeathani" | "monstersdeathani" => (
                        "HideMonsterDeathAnimation",
                        "Monsters Death Animation is",
                        "Hidden",
                        "Shown",
                    ),
                    "hpnumbers" => ("HideHpNumbers", "Own Hp numbers", "Hidden", "Shown"),
                    "mpnumbers" => ("HideMpNumbers", "Own Mp numbers", "Hidden", "Shown"),
                    "muteothers" => (
                        "MuteOthersVoice",
                        "Mute others voice is",
                        "Enabled",
                        "Disabled",
                    ),
                    _ => (
                        "HideServantBalloons",
                        "Hide Pets Popup chat balloons is",
                        "Enabled",
                        "Disabled",
                    ),
                };
                message = Some(format!(
                    "{label} {}.",
                    self.status(self.toggle(field)?, on, off)
                ));
            }
            "stream" => {
                let enabled = self.toggle("StreamMode")?;
                message = Some(format!(
                    "Stream mode is {}.",
                    self.status(enabled, "Enabled", "Disabled")
                ));
                self.chat.log(if enabled{"\x1b[94mINFO\x1b[34m [FPS-UTILS]\x1b[39m - Steam Mode has been enabled, No messages will be sent in-game messages until its disabled."}else{"\x1b[94mINFO\x1b[34m [FPS-UTILS]\x1b[39m - Steam Mode has been disabled."});
            }
            "help" | "h" => return self.gui(dispatch, "help", "undefined"),
            _ => return self.gui(dispatch, "undefined", "undefined"),
        }
        if let Some(message) = message {
            self.message(dispatch, &message)?;
        }
        Ok(())
    }
}
