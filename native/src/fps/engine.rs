use crate::{
    chat::Chat,
    ports::{Port, Services},
    runtime::{Owner, Runtime},
    settings::Settings,
};
use anyhow::{Context, Result};
use indexmap::IndexMap;
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex,
    },
};
use toolbox_core::{Dispatch, FieldValue as F, HookFilter, HookOptions, RawHookOutcome};
pub(super) type Packet = BTreeMap<toolbox_core::Name, F>;
pub(super) type Cached = Arc<Mutex<Packet>>;
pub(super) struct DataIndex {
    pub important_abns: HashSet<u64>,
    pub blocked_abns: HashSet<u64>,
    pub replace_abn_ids: HashMap<u64, Value>,
    pub replace_abn_has_non_u64: bool,
    pub abn_no_effect_spam_id: Option<u64>,
    pub invisible_npcs: HashMap<u64, HashSet<u64>>,
    pub user_npcs_hz_id: Option<u64>,
    pub user_npcs: HashSet<u64>,
    pub fireworks: HashSet<u64>,
    pub smoke_bomb_id: Option<u64>,
    pub traps_ids: HashSet<u64>,
    pub important_action_scripts: HashSet<u64>,
    pub spam_ach_ids: HashSet<u64>,
    pub mote_ids: HashSet<u64>,
}
fn collect_u64_set(value: &Value) -> HashSet<u64> {
    value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|v| {
            v.as_u64().or_else(|| {
                v.as_f64()
                    .filter(|f| f.is_finite() && f.fract() == 0.0 && *f >= 0.0 && *f <= u64::MAX as f64)
                    .map(|f| f as u64)
            })
        })
        .collect()
}
impl DataIndex {
    fn build(misc: &Value, abnormal: &Value, spawns: &Value) -> Self {
        let mut replace_abn_ids = HashMap::new();
        let mut replace_abn_has_non_u64 = false;
        if let Some(map) = abnormal["ReplaceAbnIds"].as_object() {
            for (k, v) in map {
                if !crate::settings::truthy(v) {
                    continue;
                }
                if let Ok(id) = k.parse::<u64>() {
                    replace_abn_ids.insert(id, v.clone());
                } else {
                    replace_abn_has_non_u64 = true;
                }
            }
        }
        let mut invisible_npcs = HashMap::new();
        if let Some(map) = misc["InvisibleNpcs"].as_object() {
            for (k, v) in map {
                if let Ok(zone) = k.parse::<u64>() {
                    invisible_npcs.insert(zone, collect_u64_set(v));
                }
            }
        }
        Self {
            important_abns: collect_u64_set(&abnormal["ImportantAbns"]),
            blocked_abns: collect_u64_set(&abnormal["BlockedAbns"]),
            replace_abn_ids,
            replace_abn_has_non_u64,
            abn_no_effect_spam_id: abnormal["AbnNoEffectInvisibleNpcSpamId"].as_u64(),
            invisible_npcs,
            user_npcs_hz_id: spawns["UserNpcsHzId"].as_u64(),
            user_npcs: collect_u64_set(&spawns["UserNpcs"]),
            fireworks: collect_u64_set(&spawns["FireWorks"]),
            smoke_bomb_id: spawns["SmokeBombId"].as_u64(),
            traps_ids: collect_u64_set(&spawns["TrapsIds"]),
            important_action_scripts: collect_u64_set(&misc["ImportantActionScripts"]),
            spam_ach_ids: collect_u64_set(&misc["SpamAchIds"]),
            mote_ids: collect_u64_set(&spawns["MoteIds"]),
        }
    }
}
fn read_data(folder: &Path, name: &str) -> Result<Vec<u8>> {
    fs::read(folder.join(name)).with_context(|| format!("Reading FPS data {name}"))
}
pub(super) struct Data {
    pub misc: Value,
    pub abnormal: Value,
    pub spawns: Value,
    pub skills: IndexMap<String, IndexMap<String, Value>>,
    pub index: DataIndex,
    pub folder: PathBuf,
}
pub(super) struct State {
    pub me: Option<u64>,
    pub name: String,
    pub achievements: u8,
    pub range: Value,
    pub previous_raid: Option<Value>,
    pub previous_guardian: Option<Value>,
    pub switch: bool,
    pub reload_again: bool,
    pub projectile_debug: bool,
    pub abnormal_debug: bool,
    pub party: Vec<String>,
    pub users: IndexMap<u64, Cached>,
    pub hidden_users: IndexMap<u64, Cached>,
    pub npcs: IndexMap<u64, Cached>,
    pub hidden_npcs: IndexMap<u64, Cached>,
    pub pets: IndexMap<u64, Cached>,
    pub hidden_pets: IndexMap<u64, Cached>,
    pub seeds: IndexMap<u64, Cached>,
}
#[derive(Clone, Copy, Default)]
pub(super) struct FpsFlags {
    pub mode_ge_2: bool,
    pub mode_eq_3: bool,
    pub show_style: bool,
    pub hide_guild_logos: bool,
    pub mute_others_voice: bool,
    pub hide_mp_numbers: bool,
    pub hide_hp_numbers: bool,
    pub hit_me: bool,
    pub hit_other: bool,
    pub hit_damage: bool,
    pub hit_all: bool,
    pub hide_all_projectiles: bool,
    pub hide_blacklisted_projectiles: bool,
    pub pvp_traps: bool,
    pub hide_own_blacklisted_abns: bool,
    pub hide_blacklisted_abns: bool,
    pub hide_all_abns: bool,
    pub hide_blacklisted_skills: bool,
    pub hide_blacklisted_drop: bool,
    pub action_scripts: bool,
    pub hide_monster_death_animation: bool,
    pub hide_servant_balloons: bool,
    pub hide_my_servants: bool,
    pub hide_others_servants: bool,
}
impl FpsFlags {
    fn from_cfg(cfg: &Value) -> Self {
        Self {
            mode_ge_2: crate::js_number::number(&cfg["Mode"]) >= 2.0,
            mode_eq_3: super::ui::strict(&cfg["Mode"], &json!(3)),
            show_style: flag(cfg, "ShowStyle"),
            hide_guild_logos: flag(cfg, "Hideguildlogos"),
            mute_others_voice: flag(cfg, "MuteOthersVoice"),
            hide_mp_numbers: flag(cfg, "HideMpNumbers"),
            hide_hp_numbers: flag(cfg, "HideHpNumbers"),
            hit_me: flag(cfg, "Hit_Me"),
            hit_other: flag(cfg, "Hit_Other"),
            hit_damage: flag(cfg, "Hit_Damage"),
            hit_all: flag(cfg, "Hit_All"),
            hide_all_projectiles: flag(cfg, "HideAllProjectiles"),
            hide_blacklisted_projectiles: flag(cfg, "HideBlacklistedProjectiles"),
            pvp_traps: flag(cfg, "PvpTraps"),
            hide_own_blacklisted_abns: flag(cfg, "HideOwnBlacklistedAbns"),
            hide_blacklisted_abns: flag(cfg, "HideBlacklistedAbnormalities"),
            hide_all_abns: flag(cfg, "HideAllAbnormalities"),
            hide_blacklisted_skills: flag(cfg, "HideBlacklistedSkills"),
            hide_blacklisted_drop: flag(cfg, "HideBlacklistedDrop"),
            action_scripts: flag(cfg, "ActionScripts"),
            hide_monster_death_animation: flag(cfg, "HideMonsterDeathAnimation"),
            hide_servant_balloons: flag(cfg, "HideServantBalloons"),
            hide_my_servants: flag(cfg, "HideMyServants"),
            hide_others_servants: flag(cfg, "HideOthersServants"),
        }
    }
    fn to_bits(self) -> u32 {
        (u32::from(self.mode_ge_2))
            | (u32::from(self.mode_eq_3) << 1)
            | (u32::from(self.show_style) << 2)
            | (u32::from(self.hide_guild_logos) << 3)
            | (u32::from(self.mute_others_voice) << 4)
            | (u32::from(self.hide_mp_numbers) << 5)
            | (u32::from(self.hide_hp_numbers) << 6)
            | (u32::from(self.hit_me) << 7)
            | (u32::from(self.hit_other) << 8)
            | (u32::from(self.hit_damage) << 9)
            | (u32::from(self.hit_all) << 10)
            | (u32::from(self.hide_all_projectiles) << 11)
            | (u32::from(self.hide_blacklisted_projectiles) << 12)
            | (u32::from(self.pvp_traps) << 13)
            | (u32::from(self.hide_own_blacklisted_abns) << 14)
            | (u32::from(self.hide_blacklisted_abns) << 15)
            | (u32::from(self.hide_all_abns) << 16)
            | (u32::from(self.hide_blacklisted_skills) << 17)
            | (u32::from(self.hide_blacklisted_drop) << 18)
            | (u32::from(self.action_scripts) << 19)
            | (u32::from(self.hide_monster_death_animation) << 20)
            | (u32::from(self.hide_servant_balloons) << 21)
            | (u32::from(self.hide_my_servants) << 22)
            | (u32::from(self.hide_others_servants) << 23)
    }
    fn from_bits(bits: u32) -> Self {
        Self {
            mode_ge_2: (bits & (1 << 0)) != 0,
            mode_eq_3: (bits & (1 << 1)) != 0,
            show_style: (bits & (1 << 2)) != 0,
            hide_guild_logos: (bits & (1 << 3)) != 0,
            mute_others_voice: (bits & (1 << 4)) != 0,
            hide_mp_numbers: (bits & (1 << 5)) != 0,
            hide_hp_numbers: (bits & (1 << 6)) != 0,
            hit_me: (bits & (1 << 7)) != 0,
            hit_other: (bits & (1 << 8)) != 0,
            hit_damage: (bits & (1 << 9)) != 0,
            hit_all: (bits & (1 << 10)) != 0,
            hide_all_projectiles: (bits & (1 << 11)) != 0,
            hide_blacklisted_projectiles: (bits & (1 << 12)) != 0,
            pvp_traps: (bits & (1 << 13)) != 0,
            hide_own_blacklisted_abns: (bits & (1 << 14)) != 0,
            hide_blacklisted_abns: (bits & (1 << 15)) != 0,
            hide_all_abns: (bits & (1 << 16)) != 0,
            hide_blacklisted_skills: (bits & (1 << 17)) != 0,
            hide_blacklisted_drop: (bits & (1 << 18)) != 0,
            action_scripts: (bits & (1 << 19)) != 0,
            hide_monster_death_animation: (bits & (1 << 20)) != 0,
            hide_servant_balloons: (bits & (1 << 21)) != 0,
            hide_my_servants: (bits & (1 << 22)) != 0,
            hide_others_servants: (bits & (1 << 23)) != 0,
        }
    }
}
pub(super) struct Engine {
    pub state: Mutex<State>,
    pub settings: Arc<Settings>,
    pub flags_packed: AtomicU64,
    pub flags_lock: Mutex<()>,
    pub data: Data,
    pub runtime: Runtime,
    pub owner: Owner,
    pub chat: Arc<Chat>,
    pub prefix: String,
    pub major: u32,
    pub clock: crate::ports::Millis,
    /// Settings changes made by this game's own commands since the last poll.
    pub chat_changes: AtomicU64,
    pub mail: Arc<super::menu::Mailbox>,
    pub game: Arc<crate::game::GameState>,
}
impl Engine {
    #[inline]
    fn rev_tag(rev: u64) -> u64 {
        ((rev & 0x7FFF_FFFF) | 0x8000_0000) << 32
    }
    pub(super) fn flags(&self) -> FpsFlags {
        let rev = self.settings.revision();
        let expected_tag = Self::rev_tag(rev);
        let packed = self.flags_packed.load(Ordering::Acquire);
        if (packed & 0xFFFF_FFFF_0000_0000) == expected_tag {
            return FpsFlags::from_bits(packed as u32);
        }
        let _guard = self.flags_lock.lock().unwrap();
        let rev = self.settings.revision();
        let expected_tag = Self::rev_tag(rev);
        let packed = self.flags_packed.load(Ordering::Acquire);
        if (packed & 0xFFFF_FFFF_0000_0000) == expected_tag {
            return FpsFlags::from_bits(packed as u32);
        }
        let cfg = self.settings.data_shared();
        let flags = FpsFlags::from_cfg(&cfg);
        self.flags_packed
            .store(expected_tag | u64::from(flags.to_bits()), Ordering::Release);
        flags
    }
}
pub(super) enum Effect {
    Packet(String, u32, Value),
    Cached(String, u32, Packet),
    Command(Vec<String>),
    Message(String),
    HidePet(Value),
    Log(String),
}
pub(super) fn value(event: &Packet, key: &str) -> Value {
    event
        .get(key)
        .map(crate::game_model::value)
        .unwrap_or(Value::Null)
}
pub(super) fn number(event: &Packet, key: &str) -> f64 {
    match event.get(key) {
        Some(F::Byte(v)) => f64::from(*v),
        Some(F::Int16(v)) => f64::from(*v),
        Some(F::UInt16(v)) => f64::from(*v),
        Some(F::Int32(v)) => f64::from(*v),
        Some(F::UInt32(v)) => f64::from(*v),
        Some(F::Int64(v)) => *v as f64,
        Some(F::UInt64(v)) => *v as f64,
        Some(F::Float(v)) => f64::from(*v),
        Some(F::Double(v) | F::Angle(v)) => *v,
        Some(F::Bool(v)) => if *v { 1.0 } else { 0.0 },
        Some(other) => crate::js_number::number(&crate::game_model::value(other)),
        None => f64::NAN,
    }
}
pub(super) fn gid(event: &Packet, key: &str) -> u64 {
    match event.get(key) {
        Some(F::UInt64(v)) => *v,
        Some(F::UInt32(v)) => u64::from(*v),
        Some(F::UInt16(v)) => u64::from(*v),
        Some(F::Byte(v)) => u64::from(*v),
        Some(F::Int64(v)) if *v >= 0 => *v as u64,
        Some(F::Int32(v)) if *v >= 0 => *v as u64,
        Some(F::Int16(v)) if *v >= 0 => *v as u64,
        _ => 0,
    }
}
pub(super) fn string(event: &Packet, key: &str) -> String {
    match event.get(key) {
        Some(F::String(value)) => value.clone(),
        _ => "undefined".into(),
    }
}
pub(super) fn flag(cfg: &Value, key: &str) -> bool {
    crate::settings::truthy(&cfg[key])
}
pub(super) fn has(values: &Value, entry: &Value) -> bool {
    values
        .as_array()
        .is_some_and(|values| values.iter().any(|v| super::ui::strict(v, entry)))
}
pub(super) fn has_u64(values: &Value, entry: u64) -> bool {
    let target = entry as f64;
    values.as_array().is_some_and(|values| {
        values.iter().any(|v| {
            v.as_u64().is_some_and(|n| n == entry)
                || (v.is_number() && crate::js_number::number(v) == target)
        })
    })
}
pub(super) fn has_str(values: &Value, entry: &str) -> bool {
    values
        .as_array()
        .is_some_and(|values| values.iter().any(|v| v.as_str() == Some(entry)))
}
pub(super) fn fmt_u32(mut n: u32, buf: &mut [u8; 10]) -> &str {
    let mut i = buf.len();
    loop {
        i -= 1;
        buf[i] = b'0' + (n % 10) as u8;
        n /= 10;
        if n == 0 {
            break;
        }
    }
    std::str::from_utf8(&buf[i..]).unwrap()
}
pub(super) fn set(event: &mut Packet, key: &str, val: Value) {
    let replacement = match event.get(key) {
        Some(F::Byte(_)) => F::Byte(crate::js_number::number(&val) as u8),
        Some(F::Int16(_)) => F::Int16(crate::js_number::number(&val) as i16),
        Some(F::UInt16(_)) => F::UInt16(crate::js_number::number(&val) as u16),
        Some(F::Int32(_)) => F::Int32(crate::js_number::number(&val) as i32),
        Some(F::UInt32(_)) => F::UInt32(crate::js_number::number(&val) as u32),
        Some(F::Int64(_)) => F::Int64(val.as_i64().unwrap_or(0)),
        Some(F::UInt64(_)) => F::UInt64(val.as_u64().unwrap_or(0)),
        Some(F::Float(_)) => F::Float(crate::js_number::number(&val) as f32),
        Some(F::Double(_)) => F::Double(crate::js_number::number(&val)),
        Some(F::Angle(_)) => F::Angle(crate::js_number::number(&val)),
        Some(F::Bool(_)) => F::Bool(crate::settings::truthy(&val)),
        Some(F::String(_)) => F::String(val.as_str().unwrap_or("").into()),
        Some(F::Array(_)) if val.as_array().is_some_and(Vec::is_empty) => F::Array(vec![]),
        _ => {
            if let Some(value) = val.as_str() {
                F::String(value.into())
            } else if let Some(value) = val.as_bool() {
                F::Bool(value)
            } else {
                F::UInt32(val.as_u64().unwrap_or(0) as u32)
            }
        }
    };
    event.insert(key.into(), replacement);
}
pub(super) fn position(event: &Packet, key: &str) -> Value {
    value(event, key)
}
pub(super) fn update(
    cache: &mut IndexMap<u64, Cached>,
    id: u64,
    callback: impl FnOnce(&mut Packet),
) {
    if let Some(packet) = cache.get(&id) {
        callback(&mut packet.lock().unwrap());
    }
}
impl Engine {
    pub fn debug(&self, name: &str, kind: &str, from: &str, target: &str, id: u32) -> String {
        let stamp = chrono::DateTime::from_timestamp_millis((self.clock)() as i64)
            .map(|stamp| stamp.format("%H:%M:%S%.3fZ").to_string())
            .unwrap_or_default();
        format!("[\x1b[37m{stamp}\x1b[39m] \x1b[91m->\x1b[39m \x1b[36m{name}\x1b[39m \x1b[35m{kind}\x1b[39m \x1b[97m{from}\x1b[39m \x1b[32m'{target}'\x1b[39m: \x1b[94mID\x1b[39m \"\x1b[31m{id}\x1b[39m\x1b[49m\x1b[0m\"")
    }
    pub fn me(&self, id: u64) -> bool {
        self.state.lock().unwrap().me == Some(id)
    }
    pub fn color(&self, key: &str) -> String {
        self.data.misc["HexColors"][key]
            .as_str()
            .unwrap_or("")
            .into()
    }
    pub fn message(&self, dispatch: &mut Dispatch, text: &str) -> Result<()> {
        if !self.settings.enabled("StreamMode") {
            self.chat.message(
                dispatch,
                Some(&self.prefix),
                &format!("<font color=\"{}\">{text}</font>", self.color("LPrC")),
            )?;
        }
        Ok(())
    }
    pub fn user_version(&self) -> u32 {
        if self.major >= 99 {
            16
        } else {
            15
        }
    }
    pub fn appearance(&self, event: &mut Packet, cfg: &Value) -> bool {
        let mut modified = false;
        if flag(cfg, "ShowStyle") {
            let class = number(event, "templateId") as usize % 100;
            set(
                event,
                "weapon",
                self.data.misc["StarterWeaponIds"]
                    .get(class.wrapping_sub(1))
                    .cloned()
                    .unwrap_or(Value::Null),
            );
            for key in [
                "body",
                "hand",
                "feet",
                "underwear",
                "head",
                "face",
                "title",
                "weaponDye",
                "bodyDye",
                "handDye",
                "feetDye",
                "weaponEnchant",
                "styleHead",
                "styleFace",
                "styleBack",
                "styleWeapon",
                "styleBody",
                "underwearDye",
                "styleBackDye",
                "styleHeadDye",
                "styleFaceDye",
                "styleFootprint",
                "styleHeadScale",
                "styleFaceScale",
                "styleBackScale",
                "styleBodyDye",
            ] {
                set(event, key, json!(0));
            }
            if number(event, "mount") != 0.0 && number(event, "mount").is_finite() {
                set(event, "mount", self.data.misc["MountToReplaceId"].clone());
            }
            for key in ["showFace", "showStyle", "usedStyleHeadTransform"] {
                set(event, key, json!(false));
            }
            set(event, "icons", json!([]));
            modified = true;
        }
        if flag(cfg, "Hideguildlogos") {
            set(event, "guildLogo", json!(""));
            set(event, "guildLogoId", json!(0));
            modified = true;
        }
        if flag(cfg, "MuteOthersVoice") {
            if let Some(F::Customize(appearance)) = event.get_mut("appearance") {
                appearance.voice = self.data.misc["InvalidVoiceId"].as_u64().unwrap_or(0) as u8;
            }
            modified = true;
        }
        modified
    }
    pub fn run(self: &Arc<Self>, dispatch: &mut Dispatch, effects: Vec<Effect>) -> Result<()> {
        for effect in effects {
            match effect {
                Effect::Log(message) => self.chat.log(&message),
                Effect::Packet(name, version, event) => {
                    crate::packet::send(dispatch, &name, version, event)?;
                }
                Effect::Cached(name, version, event) => {
                    dispatch.write_message(name.starts_with("C_"), &name, Some(version), &event)?;
                }
                Effect::Command(args) => {
                    self.command(dispatch, &args)?;
                }
                Effect::Message(message) => self.message(dispatch, &message)?,
                Effect::HidePet(event) => {
                    let weak = Arc::downgrade(self);
                    self.runtime
                        .clone()
                        .timer(&self.owner, 0, None, move |_, dispatch, _| {
                            if let Some(engine) = weak.upgrade() {
                                engine.pet_location(dispatch, &event, -100.0)?;
                            }
                            Ok(())
                        })?;
                }
            }
        }
        Ok(())
    }
    pub fn pet_location(&self, dispatch: &mut Dispatch, event: &Value, z: f64) -> Result<()> {
        let mut loc = event["loc"].clone();
        loc["z"] = json!(crate::js_number::number(&loc["z"]) + z);
        crate::packet::send(
            dispatch,
            "S_NPC_LOCATION",
            3,
            json!({"gameId":event["gameId"],"loc":loc,"w":event["w"],"speed":300,"dest":loc,"type":7}),
        )?;
        crate::packet::send(
            dispatch,
            "S_ABNORMALITY_SCALE_UP",
            2,
            json!({"gameId":event["gameId"],"scale":if z==0.0{1.0}else{0.001},"duration":0}),
        )?;
        Ok(())
    }
    /// Run buttons pressed on the settings page, and tell it about this game.
    fn check_mail(self: &Arc<Self>, dispatch: &mut Dispatch) -> Result<()> {
        let pressed = self.mail.waiting.swap(false, Ordering::AcqRel);
        let watched = self.mail.watched.swap(false, Ordering::AcqRel);
        if !pressed && !watched {
            return Ok(());
        }
        let in_game = self.game.snapshot().state == crate::game::State::Ingame;
        let mut result = Ok(());
        if pressed {
            let commands = std::mem::take(&mut *self.mail.commands.lock().unwrap());
            for command in commands.iter().filter(|_| in_game) {
                result = result.and(self.command(dispatch, command));
            }
        }
        let state = self.state.lock().unwrap();
        let mut game = self.mail.game.lock().unwrap();
        game.in_game = in_game;
        game.character = state.name.clone();
        game.players = state
            .users
            .values()
            .map(|user| string(&user.lock().unwrap(), "name"))
            .collect();
        game.effect_log = state.abnormal_debug;
        game.projectile_log = state.projectile_debug;
        result
    }
    pub fn gui(&self, dispatch: &mut Dispatch, page: &str, arg: &str) -> Result<()> {
        let cfg = self.settings.data_shared();
        let (users, abn, proj) = {
            let state = self.state.lock().unwrap();
            (
                state
                    .users
                    .iter()
                    .map(|(id, packet)| {
                        (
                            id.to_string(),
                            Value::Object(crate::game_model::packet(&packet.lock().unwrap())),
                        )
                    })
                    .collect(),
                state.abnormal_debug,
                state.projectile_debug,
            )
        };
        // 18,000 names that only this page shows, so they are not kept in memory.
        let npcs: Vec<Value> = if matches!(page, "npc" | "searchnpc" | "npcsearch") {
            serde_json::from_slice(&read_data(&self.data.folder, "npcData.json")?)?
        } else {
            Vec::new()
        };
        let view = super::ui::View {
            cfg: &cfg,
            misc: &self.data.misc,
            users: &users,
            skills: &self.data.skills,
            npcs: &npcs,
            abn_debug: abn,
            proj_debug: proj,
        };
        let window = super::render(&view, page, arg)?;
        crate::packet::send(
            dispatch,
            "S_ANNOUNCE_UPDATE_NOTIFICATION",
            1,
            json!({"id":0,"title":window.title,"body":super::ui::body(&window)}),
        )?;
        Ok(())
    }
}
pub(crate) fn install(
    root: &Path,
    runtime: &mut Runtime,
    owner: &Owner,
    dispatch: &mut Dispatch,
    chat: Arc<Chat>,
    clock: crate::ports::Millis,
    services: &Services,
) -> Result<Port> {
    let directory = root.join("modules/fps-utils/lib/data");
    let read = |name: &str| read_data(&directory, name);
    let settings = services.settings.get("fps-utils")?;
    let initial_rev = settings.revision();
    let initial_cfg = settings.data_shared();
    let misc: Value = serde_json::from_slice(&read("miscData.json")?)?;
    let abnormal: Value = serde_json::from_slice(&read("abnormalities.json")?)?;
    let spawns: Value = serde_json::from_slice(&read("userSpawns.json")?)?;
    let index = DataIndex::build(&misc, &abnormal, &spawns);
    let engine = Arc::new(Engine {
        state: Mutex::new(State {
            me: None,
            name: String::new(),
            achievements: 0,
            range: json!(0),
            previous_raid: None,
            previous_guardian: None,
            switch: false,
            reload_again: false,
            projectile_debug: false,
            abnormal_debug: false,
            party: vec![],
            users: IndexMap::new(),
            hidden_users: IndexMap::new(),
            npcs: IndexMap::new(),
            hidden_npcs: IndexMap::new(),
            pets: IndexMap::new(),
            hidden_pets: IndexMap::new(),
            seeds: IndexMap::new(),
        }),
        settings: settings.clone(),
        flags_packed: AtomicU64::new(0),
        flags_lock: Mutex::new(()),
        data: Data {
            misc,
            abnormal,
            spawns,
            skills: serde_json::from_slice(&read("skillString.json")?)?,
            index,
            folder: directory.clone(),
        },
        runtime: runtime.clone(),
        owner: owner.clone(),
        chat,
        prefix: services.label("fps-utils", "FPS"),
        major: dispatch.major_patch_version,
        clock,
        chat_changes: AtomicU64::new(0),
        mail: services.settings.fps_mail.open(),
        game: services.game.clone(),
    });
    runtime.hook_raw(
        owner,
        dispatch,
        "C_CONFIRM_UPDATE_NOTIFICATION",
        HookOptions {
            order: 100010.0,
            ..Default::default()
        },
        |_, _, _, _, _, _| RawHookOutcome::Silenced,
    )?;
    let control = runtime.clone();
    runtime.hook_parsed_readonly(
        owner,
        dispatch,
        "C_ADMIN",
        1,
        HookOptions {
            order: 100010.0,
            filter: HookFilter {
                fake: None,
                ..Default::default()
            },
            once: false,
        },
        move |dispatch, event, _, _| {
            let command = string(event, "command");
            if !command.contains(';') {
                return None;
            }
            for line in command.split(';') {
                if let Ok(args) = crate::commands::parse_args(line) {
                    let _ = control.clone().execute(dispatch, &args);
                }
            }
            Some(false)
        },
    )?;
    super::packets::install(&engine, runtime, owner, dispatch)?;
    for name in ["0", "1", "2", "3"] {
        let engine = engine.clone();
        runtime.register_command(owner, &[name], move |_, dispatch, _| {
            engine.command(dispatch, &["mode".into(), name.into()])?;
            Ok(Value::Null)
        })?;
    }
    let state = engine.clone();
    runtime.register_command(
        owner,
        &["fps", "!fps", "fps-utils", "!fps-utils"],
        move |_, dispatch, args| {
            state.command(dispatch, args)?;
            Ok(Value::Null)
        },
    )?;
    let polled = engine.clone();
    let last_rev = AtomicU64::new(initial_rev);
    let last_cfg = Mutex::new(initial_cfg);
    let saved = engine.clone();
    let restored = engine;
    Ok(Port {
        owner: owner.clone(),
        settings: Some(settings),
        save: true,
        cleanup: None,
        poll: Some(Arc::new(move |dispatch| {
            polled.check_mail(dispatch)?;
            let from_chat = polled.chat_changes.swap(0, Ordering::Relaxed);
            let rev = polled.settings.revision();
            let last = last_rev.swap(rev, Ordering::AcqRel);
            if last == rev {
                return Ok(());
            }
            let next = polled.settings.data_shared();
            let prev = std::mem::replace(&mut *last_cfg.lock().unwrap(), next.clone());
            // Refresh cached flags immediately.
            let _ = polled.flags();
            if rev.wrapping_sub(last) != from_chat {
                return polled.apply_settings(dispatch, &prev, &next);
            }
            let prev_mode = crate::js_number::number(&prev["Mode"]);
            let next_mode = crate::js_number::number(&next["Mode"]);
            if prev_mode != next_mode {
                if next_mode == 3.0 {
                    polled.players(dispatch, true)?;
                } else if prev_mode == 3.0 {
                    polled.players(dispatch, false)?;
                }
            }
            if flag(&prev, "OnlyParty") != flag(&next, "OnlyParty") && next_mode != 3.0 {
                if flag(&next, "OnlyParty") {
                    let entries = {
                        let state = polled.state.lock().unwrap();
                        super::commands::ids(&state.users)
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
                            polled.show_player(dispatch, &name)?;
                        } else {
                            polled.hide_player(dispatch, &name)?;
                        }
                    }
                } else {
                    polled.players(dispatch, false)?;
                }
            }
            if flag(&prev, "HideMyServants") != flag(&next, "HideMyServants") {
                polled.npcs(dispatch, "pet", "own", flag(&next, "HideMyServants"))?;
            }
            if flag(&prev, "HideOthersServants") != flag(&next, "HideOthersServants") {
                polled.npcs(dispatch, "pet", "others", flag(&next, "HideOthersServants"))?;
            }
            if flag(&prev, "HideMySummons") != flag(&next, "HideMySummons") {
                polled.npcs(dispatch, "own", "", flag(&next, "HideMySummons"))?;
            }
            if flag(&prev, "HideOthersSummons") != flag(&next, "HideOthersSummons")
                && flag(&next, "HideOthersSummons")
            {
                polled.npcs(dispatch, "others", "", true)?;
            }
            if flag(&prev, "HideBlacklistedNpcs") != flag(&next, "HideBlacklistedNpcs") {
                polled.npcs(dispatch, "bl", "", flag(&next, "HideBlacklistedNpcs"))?;
            }
            let appearance_changed = flag(&prev, "ShowStyle") != flag(&next, "ShowStyle")
                || flag(&prev, "Hideguildlogos") != flag(&next, "Hideguildlogos");
            if appearance_changed
                && !polled.state.lock().unwrap().switch
                && polled.state.lock().unwrap().me.is_some()
            {
                polled.refresh(dispatch)?;
            }
            Ok(())
        })),
        save_state: Some(Arc::new(move || {
            let state = saved.state.lock().unwrap();
            json!({
                "me": state.me,
                "name": state.name,
                "achievements": state.achievements,
                "range": state.range,
                "previous_raid": state.previous_raid,
                "previous_guardian": state.previous_guardian,
                "party": state.party,
                "projectile_debug": state.projectile_debug,
                "abnormal_debug": state.abnormal_debug,
            })
        })),
        restore_state: Some(Arc::new(move |value| {
            let mut state = restored.state.lock().unwrap();
            state.me = value["me"].as_u64();
            if let Some(name) = value["name"].as_str() {
                state.name = name.to_owned();
            }
            state.achievements = value["achievements"].as_u64().unwrap_or(0) as u8;
            if !value["range"].is_null() {
                state.range = value["range"].clone();
            }
            state.previous_raid = (!value["previous_raid"].is_null()).then(|| value["previous_raid"].clone());
            state.previous_guardian = (!value["previous_guardian"].is_null()).then(|| value["previous_guardian"].clone());
            if let Some(party) = value["party"].as_array() {
                state.party = party.iter().filter_map(|v| v.as_str().map(str::to_owned)).collect();
            }
            state.projectile_debug = value["projectile_debug"].as_bool().unwrap_or(false);
            state.abnormal_debug = value["abnormal_debug"].as_bool().unwrap_or(false);
        })),
    })
}
