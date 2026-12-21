//! Native port of Volframid/lotus-cycle 1.0.8 (`index.js`, `lib/cycle.js`,
//! `lib/followup.js`, `lib/json-store.js`, `lib/command-owner.js`).
//! The pinned JavaScript lives in `docs/lotus-cycle-reference-1.0.8` as a
//! development reference only; it is never executed by the toolbox.
//!
//! Re-entrancy: every send sets `sending` first. All hooks and listeners of this
//! module check it before taking the state lock (the original skipped its own
//! sends with the same flag, or with `fake: false` filters), so the lock is never
//! taken twice on one stack.
use crate::{
    chat::Chat,
    game::{GameState, State as GameStateKind},
    game_model::{self, Model},
    ports::{Millis, Port, Services},
    runtime::{Owner, Runtime},
};
use anyhow::{bail, ensure, Context, Result};
use indexmap::{IndexMap, IndexSet};
use serde_json::{json, Map, Value};
use std::{
    collections::{BTreeMap, BTreeSet, HashSet, VecDeque},
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc, Mutex, OnceLock,
    },
};
use toolbox_core::{Dispatch, HookFilter, HookOptions, ParsedHookOutcome};

pub const ID: &str = "lotus-cycle";
const DEFAULT_CONFIG: &str = include_str!("../assets/lotus-cycle/default-config.json");
const DUNGEON_ZONES: &str = include_str!("../assets/lotus-cycle/dungeon-zones.json");
const NATIVE_ORDER: f64 = -9000006.0;
const LATE_ORDER: f64 = 9000001.0;
const PRESENTATION_ORDER: f64 = 9000002.0;
const REMOVAL_CONFIRM_MS: u64 = 250;
const MAX_DURATION: f64 = 86_400_000.0;
const COSMETIC_AURAS: [u64; 2] = [97950017, 99950017];
const LANCER_BLOCKS: [u32; 4] = [20100, 20200, 20230, 20240];
const BERSERKER_BLOCKS: [u32; 5] = [20100, 20200, 20230, 20231, 20300];

fn dungeon_zones() -> &'static HashSet<i64> {
    static ZONES: OnceLock<HashSet<i64>> = OnceLock::new();
    ZONES.get_or_init(|| {
        let data: Map<String, Value> =
            serde_json::from_str(DUNGEON_ZONES).expect("Compiled Lotus dungeon zones");
        data.keys().filter_map(|key| key.parse().ok()).collect()
    })
}
fn block_ids(class: &str) -> Option<&'static [u32]> {
    match class {
        "lancer" => Some(&LANCER_BLOCKS),
        "berserker" => Some(&BERSERKER_BLOCKS),
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// JavaScript value helpers
// ---------------------------------------------------------------------------
/// `Number.isInteger(value) ? value : None`.
fn js_int(value: &Value) -> Option<i64> {
    if let Some(value) = value.as_i64() {
        return Some(value);
    }
    if let Some(value) = value.as_u64() {
        return i64::try_from(value).ok();
    }
    value
        .as_f64()
        .filter(|value| value.is_finite() && value.fract() == 0.0 && value.abs() < 9.0e15)
        .map(|value| value as i64)
}
/// `Number(value)` for packet and saved numbers.
fn js_number(value: &Value) -> f64 {
    match value {
        Value::Number(number) => number.as_f64().unwrap_or(f64::NAN),
        Value::String(text) => text.trim().parse().unwrap_or(f64::NAN),
        Value::Bool(value) => f64::from(u8::from(*value)),
        Value::Null => 0.0,
        _ => f64::NAN,
    }
}
fn skill_id(packet: &Value) -> Option<u32> {
    let skill = &packet["skill"];
    let id = if skill.is_number() { skill } else { &skill["id"] };
    id.as_u64().and_then(|id| u32::try_from(id).ok())
}
fn u64_field(packet: &Value, key: &str) -> Option<u64> {
    packet[key].as_u64()
}
fn js_text(value: &Value) -> String {
    match value {
        Value::Null => "undefined".into(),
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}
fn skill_object(id: u32) -> Value {
    json!({"id":id,"type":1,"npc":false,"reserved":0,"huntingZoneId":0})
}
fn ceil_seconds(milliseconds: i128) -> i128 {
    let milliseconds = milliseconds.max(0);
    (milliseconds + 999) / 1000
}

// ---------------------------------------------------------------------------
// Configuration (index.js validateConfig)
// ---------------------------------------------------------------------------
#[derive(Clone, Debug, PartialEq)]
struct Effect {
    key: String,
    skill_id: u32,
    buff_id: u32,
    cooldown_id: u32,
}
#[derive(Clone, Debug)]
struct Config {
    raw: Value,
    enabled: bool,
    first: String,
    hide_auto_animation: bool,
    dungeon_only: bool,
    acknowledgement_ms: u64,
    retry_delay_ms: u64,
    fast_enabled: bool,
    fast_delay_ms: u64,
    cancel_after_buff: bool,
    cancel_type: i64,
    block_enabled: bool,
    block_delay_ms: u64,
    effects: Vec<Effect>,
}
impl Config {
    fn effect_for_skill(&self, id: Option<u32>) -> Option<&Effect> {
        let id = id?;
        self.effects.iter().find(|effect| effect.skill_id == id)
    }
    fn tracks(&self, id: u64) -> bool {
        self.effects
            .iter()
            .any(|effect| u64::from(effect.buff_id) == id || u64::from(effect.cooldown_id) == id)
    }
    /// The saved document: unknown keys are kept, command-changed keys updated.
    fn value(&self) -> Value {
        let mut value = self.raw.clone();
        let object = value.as_object_mut().expect("validated config object");
        object.insert("enabled".into(), json!(self.enabled));
        object.insert("hideAutoAnimation".into(), json!(self.hide_auto_animation));
        object.insert("dungeonOnly".into(), json!(self.dungeon_only));
        if let Some(fast) = object
            .get_mut("fastTransition")
            .and_then(Value::as_object_mut)
        {
            fast.insert("enabled".into(), json!(self.fast_enabled));
            fast.insert("cancelAfterBuff".into(), json!(self.cancel_after_buff));
        }
        value
    }
}
pub(crate) fn validate_config_value(data: Value) -> Result<()> {
    validate_config(data).map(|_| ())
}
fn validate_config(mut data: Value) -> Result<Config> {
    let invalid = || anyhow::anyhow!("Invalid Lotus Cycle config.");
    let object = data.as_object_mut().ok_or_else(invalid)?;
    let enabled = object.get("enabled").and_then(Value::as_bool).ok_or_else(invalid)?;
    let effects_raw = object
        .get("effects")
        .and_then(Value::as_array)
        .filter(|effects| effects.len() == 2)
        .ok_or_else(invalid)?
        .clone();
    let first = object.get("first").cloned().unwrap_or(Value::Null);
    ensure!(
        effects_raw.iter().all(Value::is_object)
            && effects_raw.iter().any(|effect| effect["key"] == first),
        "Invalid Lotus Cycle config."
    );
    let mut ids = HashSet::new();
    let mut keys = HashSet::new();
    let mut effects = vec![];
    for effect in &effects_raw {
        let key = effect["key"]
            .as_str()
            .filter(|key| !keys.contains(*key))
            .context("Invalid Lotus keys.")?
            .to_owned();
        keys.insert(key.clone());
        let mut values = [0u32; 3];
        for (slot, field) in ["skillId", "buffId", "cooldownId"].into_iter().enumerate() {
            let id = js_int(&effect[field])
                .filter(|id| *id > 0 && !ids.contains(id))
                .and_then(|id| u32::try_from(id).ok().map(|value| (id, value)))
                .context("Invalid/duplicate Lotus ID.")?;
            ids.insert(id.0);
            values[slot] = id.1;
        }
        effects.push(Effect {
            key,
            skill_id: values[0],
            buff_id: values[1],
            cooldown_id: values[2],
        });
    }
    let mut timings = [0u64; 2];
    for (slot, key) in ["acknowledgementMs", "retryDelayMs"].into_iter().enumerate() {
        timings[slot] = object
            .get(key)
            .and_then(js_int)
            .filter(|value| (500..=5000).contains(value))
            .with_context(|| format!("Invalid {key}."))? as u64;
    }
    object.remove("maxAttempts");
    for key in ["hideAutoAnimation", "dungeonOnly"] {
        if object.get(key).is_none_or(Value::is_null) {
            object.insert(key.into(), json!(key == "hideAutoAnimation"));
        }
    }
    let dungeon_only = object["dungeonOnly"]
        .as_bool()
        .context("Invalid dungeonOnly.")?;
    let hide_auto_animation = object["hideAutoAnimation"]
        .as_bool()
        .context("Invalid hideAutoAnimation.")?;
    if object.get("fastTransition").is_none_or(Value::is_null) {
        object.insert(
            "fastTransition".into(),
            json!({"enabled":true,"delayAfterBuffMs":0}),
        );
    }
    let fast = object
        .get_mut("fastTransition")
        .and_then(Value::as_object_mut)
        .context("Invalid fastTransition settings.")?;
    for (key, default) in [
        ("cancelAfterBuff", json!(true)),
        ("cancelType", json!(0)),
        ("blockCancel", json!({"enabled":true,"delayAfterBuffMs":100})),
    ] {
        if fast.get(key).is_none_or(Value::is_null) {
            fast.insert(key.into(), default);
        }
    }
    let block = &fast["blockCancel"];
    let block_enabled = block["enabled"].as_bool();
    let block_delay = js_int(&block["delayAfterBuffMs"]).filter(|value| (0..=400).contains(value));
    let (Some(block_enabled), Some(block_delay)) = (block_enabled, block_delay) else {
        bail!("Invalid blockCancel settings.");
    };
    let fast_enabled = fast.get("enabled").and_then(Value::as_bool);
    let fast_delay = fast
        .get("delayAfterBuffMs")
        .and_then(js_int)
        .filter(|value| (0..=400).contains(value));
    let cancel_after_buff = fast.get("cancelAfterBuff").and_then(Value::as_bool);
    let cancel_type = fast
        .get("cancelType")
        .and_then(js_int)
        .filter(|value| (0..=2147483647).contains(value));
    let (Some(fast_enabled), Some(fast_delay), Some(cancel_after_buff), Some(cancel_type)) =
        (fast_enabled, fast_delay, cancel_after_buff, cancel_type)
    else {
        bail!("Invalid fastTransition settings.");
    };
    let first = first.as_str().unwrap_or_default().to_owned();
    Ok(Config {
        raw: data,
        enabled,
        first,
        hide_auto_animation,
        dungeon_only,
        acknowledgement_ms: timings[0],
        retry_delay_ms: timings[1],
        fast_enabled,
        fast_delay_ms: fast_delay as u64,
        cancel_after_buff,
        cancel_type,
        block_enabled,
        block_delay_ms: block_delay as u64,
        effects,
    })
}

// ---------------------------------------------------------------------------
// JSON store (lib/json-store.js)
// ---------------------------------------------------------------------------
fn decode(raw: &[u8]) -> Result<String> {
    let utf16 = |bytes: &[u8], big: bool| -> Result<String> {
        ensure!(bytes.len() % 2 == 0, "Truncated UTF-16 data.");
        let units: Vec<u16> = bytes
            .chunks_exact(2)
            .map(|pair| {
                if big {
                    u16::from_be_bytes([pair[0], pair[1]])
                } else {
                    u16::from_le_bytes([pair[0], pair[1]])
                }
            })
            .collect();
        Ok(String::from_utf16_lossy(&units))
    };
    let opener = |byte: u8| matches!(byte, b' ' | b'\t' | b'\r' | b'\n' | b'{' | b'[');
    if raw.starts_with(&[0xff, 0xfe]) {
        return utf16(&raw[2..], false);
    }
    if raw.starts_with(&[0xfe, 0xff]) {
        return utf16(&raw[2..], true);
    }
    // Some Windows editors save UTF-16 without a byte-order mark.
    if raw.len() >= 2 && raw[1] == 0 && opener(raw[0]) {
        return utf16(raw, false);
    }
    if raw.len() >= 2 && raw[0] == 0 && opener(raw[1]) {
        return utf16(raw, true);
    }
    let text = String::from_utf8_lossy(raw);
    Ok(text.strip_prefix('\u{feff}').unwrap_or(&text).to_owned())
}
fn is_object(value: &Value) -> bool {
    value.is_object()
}
fn validate_state(data: Value) -> Result<Value> {
    ensure!(is_object(&data), "State must be a JSON object.");
    for state in data.as_object().unwrap().values() {
        ensure!(is_object(state), "Invalid character state.");
        for field in ["buffs", "cooldowns", "reuse"] {
            let Some(value) = state.get(field) else {
                continue;
            };
            ensure!(
                value.as_object().is_some_and(|map| map
                    .values()
                    .all(|value| value.as_f64().is_some_and(|v| v.is_finite() && v >= 0.0))),
                "Invalid saved {field}."
            );
        }
        if let Some(known) = state.get("knownCooldowns") {
            ensure!(
                known.as_array().is_some_and(|ids| ids
                    .iter()
                    .all(|id| js_int(id).is_some_and(|id| id > 0))),
                "Invalid saved knownCooldowns."
            );
        }
        if let Some(armed) = state.get("armed") {
            ensure!(armed.is_boolean(), "Invalid saved armed flag.");
        }
        if let Some(last) = state.get("last") {
            ensure!(last.is_null() || last.is_string(), "Invalid saved Lotus key.");
        }
    }
    Ok(data)
}
fn iso_stamp() -> String {
    chrono::Utc::now()
        .to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
        .replace([':', '.'], "-")
}
fn atomic_write(file: &Path, text: &str) -> Result<()> {
    let temporary = PathBuf::from(format!("{}.tmp", file.display()));
    let result = (|| -> Result<()> {
        let mut handle = fs::File::create(&temporary)?;
        handle.write_all(text.as_bytes())?;
        // Rename alone does not flush pending data before a power loss.
        handle.sync_all()?;
        drop(handle);
        fs::rename(&temporary, file)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result
}
fn is_state_file(file: &Path) -> bool {
    file.file_name().and_then(|name| name.to_str()) == Some("state.json")
}
fn store_write(file: &Path, data: &Value) -> Result<()> {
    let text = format!("{}\n", serde_json::to_string_pretty(data)?);
    if is_state_file(file) {
        validate_state(data.clone())?;
        // Publish a durable, validated recovery copy before replacing the primary.
        atomic_write(&PathBuf::from(format!("{}.last-good", file.display())), &text)?;
    }
    atomic_write(file, &text)
}
static BACKUP_SERIAL: AtomicU64 = AtomicU64::new(0);
fn store_read<T>(
    file: &Path,
    fallback: &Value,
    validate: impl Fn(Value) -> Result<T>,
    restore_value: impl Fn(&T) -> Value,
    recover: bool,
    warnings: &mut Vec<String>,
) -> Result<T> {
    let name = file
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("file")
        .to_owned();
    let raw = match fs::read(file) {
        Ok(raw) => raw,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return validate(fallback.clone())
        }
        Err(error) => bail!("Cannot read {name}: {error}"),
    };
    let parsed = decode(&raw).and_then(|text| {
        let value: Value = serde_json::from_str(&text)?;
        validate(value)
    });
    let error = match parsed {
        Ok(value) => return Ok(value),
        Err(error) => error,
    };
    let reason = format!("Invalid {name}: {error:#}");
    ensure!(recover, "{reason}");
    // Preserve the exact bytes before replacing an unusable local file.
    let backup = PathBuf::from(format!(
        "{}.invalid-{}-{}.bak",
        file.display(),
        iso_stamp(),
        BACKUP_SERIAL.fetch_add(1, Ordering::Relaxed) + 1
    ));
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&backup)
        .and_then(|mut handle| handle.write_all(&raw))
        .map_err(|backup_error| {
            anyhow::anyhow!("{reason} Original file kept; backup failed: {backup_error}")
        })?;
    let mut restored = validate(fallback.clone())?;
    let mut from_backup = false;
    if is_state_file(file) {
        if let Ok(value) = fs::read(format!("{}.last-good", file.display()))
            .map_err(anyhow::Error::from)
            .and_then(|raw| decode(&raw))
            .and_then(|text| Ok(serde_json::from_str::<Value>(&text)?))
            .and_then(&validate)
        {
            restored = value;
            from_backup = true;
        }
    }
    store_write(file, &restore_value(&restored)).map_err(|write_error| {
        anyhow::anyhow!(
            "{reason} Backup: {}. Recovery write failed: {write_error}",
            backup.display()
        )
    })?;
    warnings.push(format!(
        "{reason} Backup: {}. {}",
        backup.display(),
        if is_state_file(file) {
            if from_backup {
                "Saved timers recovered from the last valid state."
            } else {
                "Saved timers reset; real server buffs/cooldowns will rebuild them."
            }
        } else {
            "Default configuration restored."
        }
    ));
    Ok(restored)
}

// ---------------------------------------------------------------------------
// State
// ---------------------------------------------------------------------------
#[derive(Clone, Debug)]
struct Pending {
    kind: String,
    until: u64,
    manual: bool,
    timeout_reported: bool,
}
/// lib/cycle.js
#[derive(Default)]
struct Cycle {
    buffs: BTreeMap<u32, u64>,
    cooldowns: BTreeMap<u32, u64>,
    reuse: BTreeMap<String, u64>,
    premium_reuse: BTreeMap<String, u64>,
    last: Option<String>,
    armed: bool,
    timer: Option<u64>,
    pending: Option<Pending>,
    attempts: BTreeMap<String, u64>,
    known_cooldowns: BTreeSet<u32>,
    suspended: bool,
}
impl Cycle {
    fn active_until(&self) -> u64 {
        self.buffs.values().copied().max().unwrap_or(0)
    }
    fn ready_at(&self, effect: &Effect) -> u64 {
        [
            self.cooldowns.get(&effect.cooldown_id).copied().unwrap_or(0),
            self.reuse.get(&effect.key).copied().unwrap_or(0),
            self.premium_reuse.get(&effect.key).copied().unwrap_or(0),
        ]
        .into_iter()
        .max()
        .unwrap()
    }
    fn pending_until(&self) -> u64 {
        self.pending.as_ref().map_or(0, |pending| pending.until)
    }
}
#[derive(Clone, Debug)]
struct Route {
    class: String,
    skill_id: u32,
    skill_ids: Vec<u32>,
}
#[derive(Clone)]
struct Input {
    name: &'static str,
    version: u32,
    packet: Value,
    id: u32,
    at: u64,
    intent: u64,
}
struct Block {
    route: Route,
    requested_at: u64,
    until: u64,
    action_id: Option<u64>,
    ended_at: Option<u64>,
    pending: bool,
    intent: u64,
    hide: bool,
    press_forwarded: bool,
    release_forwarded: bool,
    press_error: Option<String>,
    release_error: Option<String>,
}
struct Window {
    serial: u64,
    lotus_id: u32,
    buff_id: u32,
    sent_at: u64,
    action_id: Option<u64>,
    stage_at: Option<u64>,
    buff_at: Option<u64>,
    end_at: Option<u64>,
    input: Option<Input>,
    fast_sent: bool,
    fallback_sent: bool,
    accepted_at: Option<u64>,
    superseded: bool,
    lotus_skill: Option<Value>,
    buff_intent: Option<u64>,
    cancel_sent: bool,
    cancel_at: Option<u64>,
    cancel_forwarded: bool,
    cancel_blocked: bool,
    cancel_intent: Option<u64>,
    block: Option<Block>,
    end_type: Option<i64>,
}
/// lib/followup.js
#[derive(Default)]
struct Followup {
    window: Option<Window>,
    timer: Option<u64>,
    expiry: Option<u64>,
    block_timer: Option<u64>,
    block_expiry: Option<u64>,
    serial: u64,
}
#[derive(Clone)]
struct PremiumSlot {
    set: i64,
    slot: i64,
    id: u32,
    amount: i64,
    ready_at: u64,
}
struct Inner {
    config: Config,
    stored: Map<String, Value>,
    character: Option<String>,
    current_zone: Option<i64>,
    location: Option<Value>,
    facing: Value,
    action: Option<u64>,
    input_until: u64,
    input_skill: Option<u32>,
    activity_timer: Option<u64>,
    boot_timer: Option<u64>,
    boot_until: u64,
    log_file: Option<PathBuf>,
    action_skill: Option<u32>,
    known_skills: Vec<Value>,
    client_intent: u64,
    consumed_intent: u64,
    auto_display_request: Option<(u32, u64)>,
    block_skills: Vec<u32>,
    block_list_seen: bool,
    manual_block_held: bool,
    hidden_block_actions: IndexMap<u64, Option<u32>>,
    transition_loading: bool,
    removal_timer: Option<u64>,
    pending_removals: IndexMap<u32, u64>,
    hidden_lotus_actions: IndexMap<u64, u32>,
    premium_slots: BTreeMap<String, PremiumSlot>,
    activity: VecDeque<Value>,
    seen_server_actions: IndexSet<u64>,
    premium_list_seen: bool,
    lotus_skill_list_seen: bool,
    lotus_skill_ids: HashSet<u32>,
    engine: Cycle,
    followup: Followup,
    alias_owned: bool,
    closed: bool,
}
#[derive(Clone)]
enum Timer {
    Cycle,
    FollowFast,
    FollowExpiry,
    FollowBlock(Route),
    FollowBlockExpiry(u64),
    Activity,
    Settle(Option<u32>, u64),
    Boot,
    Removal,
}

macro_rules! rec {
    ($this:expr, $st:expr, $stage:expr) => {
        if $st.log_file.is_some() {
            $this.write_record($st, $stage, json!({}));
        }
    };
    ($this:expr, $st:expr, $stage:expr, $data:expr) => {
        if $st.log_file.is_some() {
            let data = $data;
            $this.write_record($st, $stage, data);
        }
    };
}

struct Lotus {
    inner: Mutex<Inner>,
    sending: AtomicBool,
    runtime: Runtime,
    owner: Owner,
    model: Arc<Model>,
    game: Arc<GameState>,
    clock: Millis,
    chat: Arc<Chat>,
    prefix: String,
    dir: PathBuf,
    fallback_server: Value,
    settings_bank: Arc<crate::settings::Bank>,
    last_config_rev: AtomicU64,
}

impl Lotus {
    fn now(&self) -> u64 {
        (self.clock)()
    }
    fn config_file(&self) -> PathBuf {
        self.dir.join("config.json")
    }
    fn state_file(&self) -> PathBuf {
        self.dir.join("state.json")
    }
    fn class(&self) -> String {
        self.model.me.snapshot()["class"]
            .as_str()
            .unwrap_or_default()
            .to_owned()
    }
    fn me_game_id(&self, packet: &Value, key: &str) -> bool {
        u64_field(packet, key).is_some_and(|id| self.model.me.is(id))
    }
    fn ingame(&self) -> bool {
        self.game.snapshot().state == GameStateKind::Ingame
    }
    fn loading_screen(&self) -> bool {
        self.game.snapshot().loading
    }
    fn remaining(&self, id: u32) -> Option<f64> {
        self.model
            .me
            .abnormality(id)
            .map(|(_, remaining)| remaining as f64)
    }

    // --- timers ---------------------------------------------------------
    fn set_timer(self: &Arc<Self>, delay: u64, kind: Timer) -> Option<u64> {
        let weak = Arc::downgrade(self);
        match self
            .runtime
            .clone()
            .timer(&self.owner, delay, None, move |_, dispatch, _| {
                if let Some(this) = weak.upgrade() {
                    this.fire(dispatch, kind.clone());
                }
                Ok(())
            }) {
            Ok(id) => Some(id),
            Err(error) => {
                self.runtime.record_error(format!("Lotus Cycle: {error:#}"));
                None
            }
        }
    }
    fn clear(&self, timer: &mut Option<u64>) {
        if let Some(id) = timer.take() {
            self.runtime.clone().cancel_timer(id);
        }
    }
    fn fire(self: &Arc<Self>, d: &mut Dispatch, kind: Timer) {
        let mut guard = self.inner.lock().unwrap();
        let st = &mut *guard;
        if st.closed {
            return;
        }
        match kind {
            Timer::Cycle => {
                st.engine.timer = None;
                self.tick(st, d);
            }
            Timer::FollowFast => {
                st.followup.timer = None;
                self.cancel_lotus(st, d);
                if let Some(w) = &st.followup.window {
                    if w.input.as_ref().zip(w.buff_at).is_some_and(|(input, buff)| input.at <= buff) {
                        self.replay(st, d, "buff-confirmed");
                    }
                }
            }
            Timer::FollowExpiry => {
                st.followup.expiry = None;
                self.followup_reset(st, "observation-timeout");
            }
            Timer::FollowBlock(route) => {
                st.followup.block_timer = None;
                self.cancel_with_block(st, d, route);
            }
            Timer::FollowBlockExpiry(serial) => {
                st.followup.block_expiry = None;
                let Some(w) = st.followup.window.as_mut() else {
                    return;
                };
                if w.serial != serial || !w.block.as_ref().is_some_and(|block| block.pending) {
                    return;
                }
                let block = w.block.as_mut().unwrap();
                block.pending = false;
                let (skill, action, unanswered, ended) = (
                    block.route.skill_id,
                    block.action_id,
                    block.action_id.is_none(),
                    w.end_at.is_some(),
                );
                rec!(self, st, "LOTUS_BLOCK_ACK_TIMEOUT", json!({"skillId":skill,"actionId":action}));
                if unanswered && ended {
                    self.replay(st, d, "block-timeout-followup");
                }
            }
            Timer::Activity => {
                st.activity_timer = None;
                self.clear_activity(st);
                self.wake(st, d, false);
            }
            Timer::Settle(id, until) => {
                st.activity_timer = None;
                if st.input_skill != id || st.input_until != until {
                    return;
                }
                self.clear_activity(st);
                self.wake(st, d, false);
            }
            Timer::Boot => {
                st.boot_timer = None;
                self.sync_native_buffs(st, d);
                // A saved dungeon-only preference also starts a fresh/recovered cycle.
                if st.config.enabled && st.config.dungeon_only {
                    st.engine.armed = true;
                }
                self.confirm_removals(st, d);
                st.engine.suspended = false;
                self.wake(st, d, false);
            }
            Timer::Removal => self.confirm_removals(st, d),
        }
    }

    // --- recording --------------------------------------------------------
    fn write_record(&self, st: &mut Inner, stage: &str, data: Value) {
        let Some(file) = st.log_file.clone() else {
            return;
        };
        let mut entry = Map::new();
        entry.insert(
            "utc".into(),
            json!(chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)),
        );
        entry.insert("stage".into(), json!(stage));
        entry.insert("character".into(), json!(st.character));
        if let Value::Object(data) = data {
            entry.extend(data);
        }
        let line = format!("{}\n", Value::Object(entry));
        let result = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&file)
            .and_then(|mut handle| handle.write_all(line.as_bytes()));
        if let Err(error) = result {
            st.log_file = None;
            self.runtime.record_error(format!("Lotus Cycle log: {error}"));
        }
    }
    fn followup_state(&self, st: &Inner) -> Value {
        let Some(w) = &st.followup.window else {
            return Value::Null;
        };
        json!({"lotusId":w.lotus_id,"actionId":w.action_id,"buffAt":w.buff_at,"endAt":w.end_at,
            "skillId":w.input.as_ref().map(|input|input.id),"fastSent":w.fast_sent,"fallbackSent":w.fallback_sent,
            "acceptedAt":w.accepted_at,"superseded":w.superseded,"cancelSent":w.cancel_sent,"cancelAt":w.cancel_at,
            "cancelForwarded":w.cancel_forwarded,"block":w.block.as_ref().map(|b|json!({"skillId":b.route.skill_id,
            "class":b.route.class,"requestedAt":b.requested_at,"until":b.until,"actionId":b.action_id,"endedAt":b.ended_at,
            "pending":b.pending,"intent":b.intent,"hide":b.hide,"pressForwarded":b.press_forwarded,
            "releaseForwarded":b.release_forwarded,"pressError":b.press_error,"releaseError":b.release_error}))})
    }
    fn snapshot(&self, st: &Inner) -> Value {
        let now = self.now();
        let me = self.model.me.snapshot();
        let game = self.game.snapshot();
        let ownership: Map<String, Value> = st
            .config
            .effects
            .iter()
            .map(|effect| (effect.key.clone(), json!(self.ownership_state(st, effect))))
            .collect();
        let head = json!({"gameId":me["gameId"],"class":me["class"],"combat":me["status"]==1,
            "ingame":game.state == GameStateKind::Ingame,"loading":game.loading,"alive":me["alive"],
            "mounted":self.model.me.mounted(),"zone":st.current_zone,"dungeon":self.is_dungeon(st),
            "dungeonOnly":st.config.dungeon_only,"zoneAllowed":self.zone_allowed(st),
            "transitionLoading":st.transition_loading,"pendingRemovals":st.pending_removals.keys().collect::<Vec<_>>(),
            "contract":self.model.contract.active(),"hasLocation":st.location.is_some(),"action":st.action,
            "actionSkill":st.action_skill});
        let tail = json!({"inputSkill":st.input_skill,
            "inputRemainingMs":st.input_until.saturating_sub(now),"bootRemainingMs":st.boot_until.saturating_sub(now),
            "buffs":st.engine.buffs,"cooldowns":st.engine.cooldowns,"reuse":st.engine.reuse,
            "knownCooldowns":st.engine.known_cooldowns,"lotusSkillListSeen":st.lotus_skill_list_seen,
            "ownership":ownership,"premiumListSeen":st.premium_list_seen,
            "premiumSlots":st.premium_slots.iter().map(|(key,slot)|(key.clone(),json!({"set":slot.set,"slot":slot.slot,
                "type":3,"id":slot.id,"amount":slot.amount,"readyAt":slot.ready_at}))).collect::<Map<_,_>>(),
            "premiumReuse":st.engine.premium_reuse,"hideAutoAnimation":st.config.hide_auto_animation,
            "hiddenLotusActions":st.hidden_lotus_actions.keys().collect::<Vec<_>>(),
            "fastTransition":st.config.raw["fastTransition"],"followup":self.followup_state(st),
            "blockRoute":self.block_route(st).map(|r|json!({"class":r.class,"skillId":r.skill_id,"skillIds":r.skill_ids})),
            "manualBlockHeld":st.manual_block_held,"hiddenBlockActions":st.hidden_block_actions.keys().collect::<Vec<_>>(),
            "recentActivity":st.activity.iter().filter(|e| e["at"].as_u64().unwrap_or(0) + 15000 >= now).collect::<Vec<_>>(),
            "attempts":st.engine.attempts,"last":st.engine.last,"armed":st.engine.armed,"skills":st.known_skills,
            "nativeBuffs":self.model.me.abnormality_ids().into_iter().filter(|id|st.config.tracks(u64::from(*id)))
                .map(|id|json!({"id":id,"remaining":self.remaining(id)})).collect::<Vec<_>>()});
        let mut head = head;
        if let (Some(head), Value::Object(tail)) = (head.as_object_mut(), tail) {
            head.extend(tail);
        }
        head
    }

    // --- availability -----------------------------------------------------
    fn is_dungeon(&self, st: &Inner) -> bool {
        st.current_zone.is_some_and(|zone| dungeon_zones().contains(&zone))
    }
    fn zone_allowed(&self, st: &Inner) -> bool {
        !st.config.dungeon_only || self.is_dungeon(st)
    }
    fn session_available(&self, st: &Inner) -> bool {
        let me = self.model.me.snapshot();
        st.alias_owned
            && !st.closed
            && self.ingame()
            && !st.transition_loading
            && !self.loading_screen()
            && self.zone_allowed(st)
            && st.pending_removals.is_empty()
            && me["alive"] == true
            && !self.model.me.mounted()
            && !self.model.contract.active()
            && st.location.is_some()
            && self.now() >= st.boot_until
    }
    fn available(&self, st: &Inner) -> bool {
        self.session_available(st) && st.action.is_none() && st.input_until <= self.now()
    }
    fn owns_lotus(&self, st: &Inner, effect: &Effect) -> bool {
        st.lotus_skill_ids.contains(&effect.skill_id)
            || (st.premium_list_seen
                && st
                    .premium_slots
                    .get(&effect.key)
                    .is_some_and(|slot| slot.id == effect.skill_id))
    }
    fn ownership_state(&self, st: &Inner, effect: &Effect) -> &'static str {
        if self.owns_lotus(st, effect) {
            "owned"
        } else if st.lotus_skill_list_seen || st.premium_list_seen {
            "not available"
        } else {
            "awaiting server list"
        }
    }
    fn block_route(&self, st: &Inner) -> Option<Route> {
        let class = self.class();
        let ids = block_ids(&class)?;
        if !st.config.block_enabled || st.manual_block_held {
            return None;
        }
        // Use the learned base rank; variants belong to native acknowledgement only.
        let ranks: &[u32] = if class == "berserker" {
            &[20300, 20200, 20100]
        } else {
            &[20200, 20100]
        };
        let id = if st.block_list_seen {
            ranks
                .iter()
                .copied()
                .find(|rank| st.block_skills.contains(rank))?
        } else {
            20200
        };
        Some(Route {
            class,
            skill_id: id,
            skill_ids: ids.to_vec(),
        })
    }
    /// followup canSend
    fn can_send(&self, st: &Inner) -> bool {
        let Some(w) = &st.followup.window else {
            return false;
        };
        st.config.enabled
            && self.session_available(st)
            && st.engine.buffs.get(&w.buff_id).copied().unwrap_or(0) > self.now()
            && !w.block.as_ref().is_some_and(|block| block.pending)
            && (st.action == w.action_id || w.end_at.is_some() && st.action.is_none())
    }
    fn send(&self, d: &mut Dispatch, name: &str, version: u32, data: &Value) -> Result<bool> {
        self.sending.store(true, Ordering::Release);
        let result = crate::packet::send_ref(d, name, version, data);
        self.sending.store(false, Ordering::Release);
        result
    }

    // --- cycle engine (lib/cycle.js) ------------------------------------
    fn desired(&self, st: &Inner) -> Option<Effect> {
        let eligible: Vec<&Effect> = st
            .config
            .effects
            .iter()
            .filter(|effect| self.owns_lotus(st, effect))
            .collect();
        let first = *eligible.first()?;
        // A single owned Lotus reuses itself only after its real recharge expires.
        if let Some(last) = &st.engine.last {
            return Some(
                eligible
                    .iter()
                    .find(|effect| &effect.key != last)
                    .copied()
                    .unwrap_or(first)
                    .clone(),
            );
        }
        let preferred = eligible
            .iter()
            .find(|effect| effect.key == st.config.first)
            .copied()
            .unwrap_or(first);
        Some(
            eligible
                .iter()
                .fold(preferred, |best, effect| {
                    if st.engine.ready_at(effect) < st.engine.ready_at(best) {
                        effect
                    } else {
                        best
                    }
                })
                .clone(),
        )
    }
    /// cycle.buff; callers wake the cycle right after, as the original's buff() did.
    fn engine_buff(&self, st: &mut Inner, id: u32, duration: f64) {
        let Some(effect) = st
            .config
            .effects
            .iter()
            .find(|effect| effect.buff_id == id || effect.cooldown_id == id)
            .cloned()
        else {
            return;
        };
        let until = (self.now() as f64 + duration) as u64;
        if effect.buff_id == id {
            st.engine.buffs.insert(id, until);
            st.engine.last = Some(effect.key.clone());
            st.engine.armed = true;
            st.engine.pending = None;
            st.engine.attempts.clear();
            rec!(self, st, "BLESSING_CONFIRMED", json!({"kind":effect.key,"duration":duration}));
        } else {
            st.engine.cooldowns.insert(id, until);
            st.engine.known_cooldowns.insert(id);
        }
    }
    fn engine_end(&self, st: &mut Inner, id: u32) {
        let effect = st
            .config
            .effects
            .iter()
            .find(|effect| effect.cooldown_id == id)
            .cloned();
        let observed = effect.is_some() && st.engine.cooldowns.contains_key(&id);
        st.engine.buffs.remove(&id);
        st.engine.cooldowns.remove(&id);
        if observed {
            let effect = effect.unwrap();
            st.engine.attempts.remove(&effect.key);
            rec!(self, st, "LOTUS_RECHARGE_ENDED", json!({"kind":effect.key}));
        }
    }
    fn engine_reject(&self, st: &mut Inner, id: Option<u32>) {
        let Some(pending) = &st.engine.pending else {
            return;
        };
        let matches = st
            .config
            .effects
            .iter()
            .find(|effect| effect.key == pending.kind)
            .is_some_and(|effect| Some(effect.skill_id) == id);
        if matches {
            let kind = pending.kind.clone();
            rec!(self, st, "LOTUS_REJECTED", json!({"kind":kind}));
            let until = self.now() + st.config.retry_delay_ms;
            st.engine.pending.as_mut().unwrap().until = until;
        }
    }
    fn engine_manual(&self, st: &mut Inner, id: Option<u32>) {
        let Some(effect) = st.config.effect_for_skill(id).cloned() else {
            return;
        };
        st.engine.pending = Some(Pending {
            kind: effect.key,
            until: self.now() + st.config.acknowledgement_ms,
            manual: true,
            timeout_reported: false,
        });
    }
    fn engine_reset(&self, st: &mut Inner, clear: bool) {
        self.clear(&mut st.engine.timer);
        st.engine.pending = None;
        st.engine.suspended = true;
        if clear {
            let engine = &mut st.engine;
            engine.buffs.clear();
            engine.cooldowns.clear();
            engine.reuse.clear();
            engine.attempts.clear();
            engine.premium_reuse.clear();
            engine.known_cooldowns.clear();
            engine.armed = false;
            engine.last = None;
        }
    }
    fn report_missing_confirmation(&self, st: &mut Inner) {
        let now = self.now();
        let Some(pending) = st.engine.pending.as_mut() else {
            return;
        };
        if pending.until <= now && !pending.timeout_reported {
            pending.timeout_reported = true;
            let (kind, manual) = (pending.kind.clone(), pending.manual);
            let attempts = st.engine.attempts.get(&kind).copied().unwrap_or(0);
            rec!(self, st, "LOTUS_CONFIRMATION_MISSING", json!({"kind":kind,"manual":manual,"attempts":attempts}));
        }
    }
    fn wake(self: &Arc<Self>, st: &mut Inner, d: &mut Dispatch, immediate: bool) {
        self.clear(&mut st.engine.timer);
        if st.closed || st.engine.suspended || !st.config.enabled || !st.engine.armed {
            return;
        }
        let time = self.now();
        let active = st.engine.active_until();
        let effect = self.desired(st);
        self.report_missing_confirmation(st);
        if active > time {
            st.engine.timer = self.set_timer(active - time, Timer::Cycle);
            return;
        }
        let Some(effect) = effect else {
            return;
        };
        let ready = st.engine.ready_at(&effect);
        let pending = st.engine.pending_until();
        if ready > time || pending > time {
            st.engine.timer = self.set_timer(ready.max(pending) - time, Timer::Cycle);
            return;
        }
        if !self.available(st) {
            // Keep looking during combat; an unavailable action must not stop the cycle.
            if self.session_available(st) {
                st.engine.timer = self.set_timer(50, Timer::Cycle);
            }
            return;
        }
        // A real action end is a narrow opportunity: do not yield it to the next skill.
        if immediate {
            self.tick(st, d);
            return;
        }
        st.engine.timer = self.set_timer(1, Timer::Cycle);
    }
    fn tick(self: &Arc<Self>, st: &mut Inner, d: &mut Dispatch) {
        st.engine.timer = None;
        self.report_missing_confirmation(st);
        if st.engine.suspended
            || !st.config.enabled
            || !st.engine.armed
            || st.engine.active_until() > self.now()
            || !self.available(st)
        {
            self.wake(st, d, false);
            return;
        }
        let time = self.now();
        let Some(effect) = self
            .desired(st)
            .filter(|effect| st.engine.ready_at(effect) <= time && st.engine.pending_until() <= time)
        else {
            self.wake(st, d, false);
            return;
        };
        let count = st.engine.attempts.get(&effect.key).copied().unwrap_or(0);
        st.engine.attempts.insert(effect.key.clone(), count + 1);
        // Fixed pacing, unlimited attempts. Only the real speed blessing completes a cast.
        st.engine.pending = Some(Pending {
            kind: effect.key.clone(),
            until: time + st.config.acknowledgement_ms.max(st.config.retry_delay_ms),
            manual: false,
            timeout_reported: false,
        });
        rec!(self, st, "AUTO_LOTUS_REQUEST", json!({"kind":effect.key,"skillId":effect.skill_id,"attempt":count + 1}));
        match self.auto_send(st, d, &effect) {
            Ok(false) => rec!(self, st, "LOTUS_SEND_BLOCKED", json!({"kind":effect.key})),
            Err(error) => rec!(self, st, "SEND_ERROR", json!({"message":format!("{error:#}")})),
            Ok(true) => {}
        }
        self.wake(st, d, false);
    }
    fn auto_send(self: &Arc<Self>, st: &mut Inner, d: &mut Dispatch, effect: &Effect) -> Result<bool> {
        if !self.owns_lotus(st, effect) {
            return Ok(false);
        }
        self.followup_begin(st, effect);
        st.auto_display_request = st
            .config
            .hide_auto_animation
            .then(|| (effect.skill_id, self.now() + st.config.acknowledgement_ms));
        let slot = st
            .premium_slots
            .get(&effect.key)
            .filter(|slot| slot.id == effect.skill_id)
            .cloned();
        if let Some(slot) = slot {
            let packet = json!({"set":slot.set,"slot":slot.slot,"type":3,"id":slot.id});
            rec!(self, st, "AUTO_LOTUS_PACKET", json!({"name":"C_USE_PREMIUM_SLOT","version":1,
                "route":"server-premium-slot","packet":packet,"state":self.snapshot(st)}));
            return self.forward(st, d, "C_USE_PREMIUM_SLOT", 1, &packet, &effect.key);
        }
        let Some(location) = st.location.clone() else {
            return Ok(false);
        };
        // Exact native C_START_SKILL fields observed in accepted manual casts; fresh position/facing.
        let packet = json!({"skill":skill_object(effect.skill_id),
            "loc":{"x":location["x"],"y":location["y"],"z":location["z"]},"w":st.facing,
            "dest":{"x":0,"y":0,"z":0},"unk":true,"moving":false,"continue":false,"target":0u64,"unk2":false});
        rec!(self, st, "AUTO_LOTUS_PACKET", json!({"name":"C_START_SKILL","version":7,
            "route":"direct-skill","packet":packet,"state":self.snapshot(st)}));
        self.forward(st, d, "C_START_SKILL", 7, &packet, &effect.key)
    }
    fn forward(
        self: &Arc<Self>,
        st: &mut Inner,
        d: &mut Dispatch,
        name: &str,
        version: u32,
        packet: &Value,
        kind: &str,
    ) -> Result<bool> {
        match self.send(d, name, version, packet) {
            Ok(result) => {
                if !result {
                    st.auto_display_request = None;
                    self.followup_reset(st, "lotus-send-blocked");
                }
                rec!(self, st, "AUTO_LOTUS_TRANSPORT", json!({"kind":kind,"name":name,"forwarded":result,"result":result}));
                Ok(result)
            }
            Err(error) => {
                st.auto_display_request = None;
                self.followup_reset(st, "lotus-send-error");
                Err(error)
            }
        }
    }

    // --- follow-up (lib/followup.js) --------------------------------------
    fn clear_block_timer(&self, st: &mut Inner) {
        self.clear(&mut st.followup.block_timer);
    }
    fn followup_reset(&self, st: &mut Inner, reason: &str) {
        self.clear(&mut st.followup.timer);
        self.clear(&mut st.followup.expiry);
        self.clear(&mut st.followup.block_timer);
        self.clear(&mut st.followup.block_expiry);
        if let Some(w) = &st.followup.window {
            let (skill, confirmed) = (w.input.as_ref().map(|input| input.id), w.accepted_at.is_some());
            rec!(self, st, "LOTUS_FOLLOWUP_WINDOW_CLOSED", json!({"reason":reason,"skillId":skill,"confirmed":confirmed}));
        }
        st.followup.window = None;
    }
    fn followup_begin(self: &Arc<Self>, st: &mut Inner, effect: &Effect) {
        self.followup_reset(st, "next-lotus-attempt");
        st.followup.serial += 1;
        st.followup.window = Some(Window {
            serial: st.followup.serial,
            lotus_id: effect.skill_id,
            buff_id: effect.buff_id,
            sent_at: self.now(),
            action_id: None,
            stage_at: None,
            buff_at: None,
            end_at: None,
            input: None,
            fast_sent: false,
            fallback_sent: false,
            accepted_at: None,
            superseded: false,
            lotus_skill: None,
            buff_intent: None,
            cancel_sent: false,
            cancel_at: None,
            cancel_forwarded: false,
            cancel_blocked: false,
            cancel_intent: None,
            block: None,
            end_type: None,
        });
        st.followup.expiry = self.set_timer(4000, Timer::FollowExpiry);
    }
    fn followup_input(
        &self,
        st: &mut Inner,
        name: &'static str,
        version: u32,
        packet: &Value,
        id: Option<u32>,
        fake: bool,
    ) {
        let now = self.now();
        let intent = st.client_intent;
        let Some(w) = st.followup.window.as_ref() else {
            return;
        };
        let Some(id) = id.filter(|id| *id > 0 && *id < 60_000_000) else {
            return;
        };
        if w.superseded || w.accepted_at.is_some() {
            return;
        }
        if packet["press"] == false {
            self.followup_cancel_input(st, Some(id), "button-released");
            return;
        }
        if let Some(kind) = packet["skill"].get("type") {
            if *kind != 1 {
                return;
            }
        }
        // A naturally forwarded request after buff confirmation gets no immediate duplicate.
        self.clear(&mut st.followup.timer);
        let after_buff = st.followup.window.as_ref().unwrap().buff_at.is_some();
        if after_buff {
            st.followup.window.as_mut().unwrap().cancel_blocked = true;
            self.clear_block_timer(st);
        }
        st.followup.window.as_mut().unwrap().input = Some(Input {
            name,
            version,
            packet: packet.clone(),
            id,
            at: now,
            intent,
        });
        rec!(self, st, "LOTUS_FOLLOWUP_INPUT", json!({"name":name,"skillId":id,"afterBuff":after_buff,"fake":fake}));
    }
    fn followup_cancel_input(&self, st: &mut Inner, id: Option<u32>, reason: &str) {
        let Some(w) = st.followup.window.as_mut() else {
            return;
        };
        if !w.input.as_ref().is_some_and(|input| Some(input.id) == id) {
            return;
        }
        if w.buff_at.is_some() {
            w.cancel_blocked = true;
        }
        self.clear_block_timer(st);
        self.clear(&mut st.followup.timer);
        st.followup.window.as_mut().unwrap().input = None;
        rec!(self, st, "LOTUS_FOLLOWUP_INPUT_CLEARED", json!({"skillId":id,"reason":reason}));
    }
    fn followup_clear_input(&self, st: &mut Inner, reason: &str) {
        if let Some(w) = st.followup.window.as_mut() {
            w.cancel_blocked = true;
        }
        self.clear_block_timer(st);
        let input = st
            .followup
            .window
            .as_ref()
            .and_then(|w| w.input.as_ref())
            .map(|input| input.id);
        if let Some(id) = input {
            self.followup_cancel_input(st, Some(id), reason);
        }
    }
    fn followup_buff(self: &Arc<Self>, st: &mut Inner, id: u32) {
        let now = self.now();
        let intent = st.client_intent;
        let Some(w) = st.followup.window.as_mut() else {
            return;
        };
        if w.buff_id != id || w.buff_at.is_some() {
            return;
        }
        w.buff_at = Some(now);
        w.buff_intent = Some(intent);
        let data = json!({"lotusId":w.lotus_id,"actionId":w.action_id,"fromRequestMs":now - w.sent_at,
            "fromStageMs":w.stage_at.map(|stage| now as i128 - stage as i128)});
        rec!(self, st, "LOTUS_FOLLOWUP_BUFF_CONFIRMED", data);
        self.queue_fast(st);
    }
    fn followup_buff_ended(&self, st: &mut Inner, id: u32) {
        if st.followup.window.as_ref().is_some_and(|w| w.buff_id == id) {
            self.followup_reset(st, "real-speed-buff-removed");
        }
    }
    fn queue_fast(self: &Arc<Self>, st: &mut Inner) {
        let now = self.now();
        let cfg = &st.config;
        let Some(w) = st.followup.window.as_ref() else {
            return;
        };
        let Some(buff_at) = w.buff_at else {
            return;
        };
        if !cfg.fast_enabled
            || w.action_id.is_none()
            || w.end_at.is_some()
            || w.superseded
            || st.followup.timer.is_some()
            || w.cancel_sent
        {
            return;
        }
        let cancel = cfg.cancel_after_buff && !w.cancel_blocked;
        let block = if cancel { self.block_route(st) } else { None };
        let (block_delay, fast_delay) = (cfg.block_delay_ms, cfg.fast_delay_ms);
        let has_block = w.block.is_some();
        let replay = w.input.as_ref().is_some_and(|input| input.at <= buff_at) && !w.fast_sent;
        if let Some(block) = block {
            if !has_block && st.followup.block_timer.is_none() {
                let delay = (buff_at + block_delay).saturating_sub(now).max(1);
                st.followup.block_timer = self.set_timer(delay, Timer::FollowBlock(block));
            }
        }
        if !cancel && !replay {
            return;
        }
        // Run after all native abnormality hooks have updated speed/emulation state.
        let delay = (buff_at + fast_delay).saturating_sub(now).max(1);
        st.followup.timer = self.set_timer(delay, Timer::FollowFast);
    }
    fn followup_stage(
        self: &Arc<Self>,
        st: &mut Inner,
        id: Option<u32>,
        action_id: u64,
        already_seen: bool,
        skill: &Value,
    ) {
        let now = self.now();
        let Some(w) = st.followup.window.as_mut() else {
            return;
        };
        if id == Some(w.lotus_id) {
            if w.action_id.is_some_and(|current| current != action_id) {
                return;
            }
            w.action_id = Some(action_id);
            if !skill.is_null() {
                w.lotus_skill = Some(skill.clone());
            }
            w.stage_at.get_or_insert(now);
            // Native buff and stage packets can arrive in either order.
            self.queue_fast(st);
            return;
        }
        if already_seen {
            return;
        }
        let from_buff = w.buff_at.map(|buff| now - buff);
        let from_stage = w.stage_at.map(|stage| now - stage);
        let before_end = w.end_at.is_none();
        if w.input.as_ref().is_some_and(|input| Some(input.id) == id) {
            w.accepted_at = Some(now);
            let replay = w.fast_sent || w.fallback_sent;
            rec!(self, st, "LOTUS_FOLLOWUP_ACCEPTED", json!({"skillId":id,"actionId":action_id,
                "fromBuffMs":from_buff,"fromLotusStageMs":from_stage,"beforeLotusEnd":before_end,"replaySent":replay}));
        } else {
            rec!(self, st, "LOTUS_FOLLOWUP_OTHER_ACTION", json!({"skillId":id,"actionId":action_id,
                "fromBuffMs":from_buff,"fromLotusStageMs":from_stage,"beforeLotusEnd":before_end}));
        }
        if let Some(w) = st.followup.window.as_mut() {
            w.superseded = true;
        }
        self.clear(&mut st.followup.timer);
    }
    fn followup_end(
        self: &Arc<Self>,
        st: &mut Inner,
        d: &mut Dispatch,
        id: Option<u32>,
        action_id: u64,
        kind: i64,
    ) {
        let now = self.now();
        let Some(w) = st.followup.window.as_mut() else {
            return;
        };
        if id != Some(w.lotus_id) || w.action_id != Some(action_id) || w.end_at.is_some() {
            return;
        }
        w.end_at = Some(now);
        w.end_type = Some(kind);
        let data = json!({"actionId":action_id,"fromBuffMs":w.buff_at.map(|b|now - b),
            "durationMs":w.stage_at.map(|s|now - s),"type":kind,"cancelSent":w.cancel_sent,
            "cancelForwarded":w.cancel_forwarded,"fromCancelMs":w.cancel_at.map(|c|now - c)});
        self.clear_block_timer(st);
        rec!(self, st, "LOTUS_FOLLOWUP_LOTUS_END", data);
        self.clear(&mut st.followup.timer);
        let w = st.followup.window.as_ref().unwrap();
        // A block request can end Lotus before its own stage/end arrives. Never
        // replay into that intervening block; wait for its real matching end.
        if w.block.as_ref().is_some_and(|block| block.pending) {
            return;
        }
        // An end can belong to an already forwarded next skill. Only replay a request
        // captured before our own cancellation, with unchanged physical intent.
        if w.cancel_forwarded {
            let captured = w.input.as_ref().is_some_and(|input| {
                w.cancel_at.is_some_and(|cancel| input.at <= cancel)
                    && Some(input.intent) == w.cancel_intent
            });
            if captured {
                self.replay(
                    st,
                    d,
                    if kind == 0 {
                        "natural-end-fallback"
                    } else {
                        "cancel-end-followup"
                    },
                );
            }
        } else if kind == 0 {
            self.replay(st, d, "natural-end-fallback");
        }
    }
    fn cancel_lotus(self: &Arc<Self>, st: &mut Inner, d: &mut Dispatch) -> bool {
        if self.block_route(st).is_some() {
            return false;
        }
        let intent = st.client_intent;
        let can_send = self.can_send(st);
        let cfg = &st.config;
        let Some(w) = st.followup.window.as_ref() else {
            return false;
        };
        if !cfg.fast_enabled
            || !cfg.cancel_after_buff
            || w.lotus_skill.is_none()
            || w.cancel_sent
            || w.cancel_blocked
            || w.buff_at.is_none()
            || w.end_at.is_some()
            || w.superseded
            || w.accepted_at.is_some()
            || w.buff_intent != Some(intent)
            || !can_send
        {
            return false;
        }
        let now = self.now();
        let cancel_type = cfg.cancel_type;
        let w = st.followup.window.as_mut().unwrap();
        // C_CANCEL_SKILL v3 has no actionId field. canSend checks the current native
        // action locally; the wire packet retains the native Lotus SkillID exactly.
        w.cancel_sent = true;
        w.cancel_at = Some(now);
        w.cancel_intent = Some(intent);
        let packet = json!({"skill":w.lotus_skill.clone().unwrap(),"type":cancel_type});
        let (lotus, action, buff) = (w.lotus_id, w.action_id, w.buff_at.unwrap());
        match self.send(d, "C_CANCEL_SKILL", 3, &packet) {
            Ok(result) => {
                st.followup.window.as_mut().unwrap().cancel_forwarded = result;
                rec!(self, st, "LOTUS_BUFF_CANCEL_SENT", json!({"lotusId":lotus,"expectedActionId":action,
                    "type":cancel_type,"fromBuffMs":self.now() - buff,"forwarded":result}));
            }
            Err(error) => rec!(self, st, "LOTUS_BUFF_CANCEL_ERROR", json!({"message":format!("{error:#}")})),
        }
        // A forwarded request is not proof of server cancellation. Wait for a real
        // matching action end, leaving all fresh player inputs free to pass normally.
        st.followup
            .window
            .as_ref()
            .is_some_and(|w| w.cancel_forwarded)
    }
    fn send_block(&self, st: &mut Inner, d: &mut Dispatch, id: u32) -> (bool, bool, Option<String>, Option<String>) {
        // Same native press/release construction, using this module's fresh position.
        let location = st.location.clone().unwrap_or(Value::Null);
        let packet = |press: bool| {
            json!({"skill":skill_object(id),"press":press,
                "loc":{"x":location["x"],"y":location["y"],"z":location["z"]},"w":st.facing})
        };
        let (press, release) = (packet(true), packet(false));
        rec!(self, st, "LOTUS_BLOCK_PACKET", json!({"name":"C_PRESS_SKILL","version":4,
            "pressPacket":press,"releasePacket":release}));
        let mut result = (false, false, None, None);
        match self.send(d, "C_PRESS_SKILL", 4, &press) {
            Ok(forwarded) => result.0 = forwarded,
            Err(error) => result.2 = Some(format!("{error:#}")),
        }
        // Always attempt release, even if another hook blocked or failed on press.
        match self.send(d, "C_PRESS_SKILL", 4, &release) {
            Ok(forwarded) => result.1 = forwarded,
            Err(error) => result.3 = Some(format!("{error:#}")),
        }
        result
    }
    fn cancel_with_block(self: &Arc<Self>, st: &mut Inner, d: &mut Dispatch, route: Route) {
        let current = self.block_route(st);
        let intent = st.client_intent;
        let can_send = self.can_send(st);
        let cfg = &st.config;
        let Some(w) = st.followup.window.as_ref() else {
            return;
        };
        if !cfg.fast_enabled
            || !cfg.cancel_after_buff
            || !current.is_some_and(|current| current.skill_id == route.skill_id)
            || w.block.is_some()
            || w.cancel_blocked
            || w.buff_at.is_none()
            || w.action_id.is_none()
            || w.end_at.is_some()
            || w.superseded
            || w.accepted_at.is_some()
            || w.buff_intent != Some(intent)
            || !can_send
        {
            return;
        }
        let now = self.now();
        let serial = w.serial;
        st.followup.window.as_mut().unwrap().block = Some(Block {
            route: route.clone(),
            requested_at: now,
            until: now + 500,
            action_id: None,
            ended_at: None,
            pending: true,
            intent,
            hide: false,
            press_forwarded: false,
            release_forwarded: false,
            press_error: None,
            release_error: None,
        });
        st.followup.block_expiry = self.set_timer(500, Timer::FollowBlockExpiry(serial));
        let (press, release, press_error, release_error) = self.send_block(st, d, route.skill_id);
        let Some(w) = st.followup.window.as_mut() else {
            return;
        };
        let (action, buff) = (w.action_id, w.buff_at.unwrap_or(now));
        if let Some(block) = w.block.as_mut() {
            block.press_forwarded = press;
            block.release_forwarded = release;
            block.press_error = press_error.clone();
            block.release_error = release_error.clone();
            block.hide = press && release;
            if !press {
                block.pending = false;
            }
        }
        rec!(self, st, "LOTUS_BLOCK_CANCEL_SENT", json!({"pressForwarded":press,"releaseForwarded":release,
            "pressError":press_error,"releaseError":release_error,"skillId":route.skill_id,"class":route.class,
            "expectedLotusActionId":action,"fromBuffMs":self.now() - buff}));
    }
    fn block_stage(&self, st: &mut Inner, id: Option<u32>, action_id: u64, already_seen: bool) -> bool {
        let now = self.now();
        let intent = st.client_intent;
        let Some(w) = st.followup.window.as_mut() else {
            return false;
        };
        let (end_at, end_type, stage_at, superseded) = (w.end_at, w.end_type, w.stage_at, w.superseded);
        let Some(b) = w.block.as_mut() else {
            return false;
        };
        if superseded
            || b.ended_at.is_some()
            || !b.press_forwarded
            || b.intent != intent
            || !id.is_some_and(|id| b.route.skill_ids.contains(&id))
        {
            return false;
        }
        if b.action_id == Some(action_id) {
            return true;
        }
        if already_seen
            || b.action_id.is_some()
            || !b.pending
            || now > b.until
            || end_at.is_none()
            || end_type != Some(6)
        {
            return false;
        }
        b.action_id = Some(action_id);
        let requested = b.requested_at;
        rec!(self, st, "LOTUS_BLOCK_ACTION_CONFIRMED", json!({"skillId":id,"actionId":action_id,
            "fromBlockRequestMs":now - requested,
            "lotusDurationMs":end_at.unwrap() as i128 - stage_at.unwrap_or(0) as i128}));
        true
    }
    fn block_end(self: &Arc<Self>, st: &mut Inner, d: &mut Dispatch, id: Option<u32>, action_id: u64) -> bool {
        let now = self.now();
        let intent = st.client_intent;
        let Some(w) = st.followup.window.as_mut() else {
            return false;
        };
        let input_at = w.input.as_ref().map(|input| input.at);
        let Some(b) = w.block.as_mut() else {
            return false;
        };
        if b.action_id != Some(action_id)
            || !id.is_some_and(|id| b.route.skill_ids.contains(&id))
            || b.ended_at.is_some()
        {
            return false;
        }
        b.ended_at = Some(now);
        b.pending = false;
        let (block_intent, requested) = (b.intent, b.requested_at);
        self.clear(&mut st.followup.block_expiry);
        rec!(self, st, "LOTUS_BLOCK_ACTION_END", json!({"skillId":id,"actionId":action_id,
            "fromBlockRequestMs":now - requested}));
        if block_intent == intent && input_at.is_some_and(|at| at <= requested) {
            self.replay(st, d, "block-end-followup");
        }
        true
    }
    fn followup_reject(self: &Arc<Self>, st: &mut Inner, d: &mut Dispatch, id: Option<u32>) {
        let now = self.now();
        let Some(w) = st.followup.window.as_mut() else {
            return;
        };
        let ended = w.end_at.is_some();
        let mut rejected_block = None;
        if let Some(b) = w.block.as_mut() {
            if b.pending
                && b.action_id.is_none()
                && id.is_some_and(|id| b.route.skill_ids.contains(&id))
            {
                b.pending = false;
                rejected_block = Some(b.requested_at);
            }
        }
        if let Some(requested) = rejected_block {
            self.clear(&mut st.followup.block_expiry);
            rec!(self, st, "LOTUS_BLOCK_REJECTED", json!({"skillId":id,"fromBlockRequestMs":now - requested}));
            if ended {
                self.replay(st, d, "block-reject-followup");
            }
        }
        let Some(w) = st.followup.window.as_ref() else {
            return;
        };
        if !w.input.as_ref().is_some_and(|input| Some(input.id) == id) {
            return;
        }
        let data = json!({"skillId":id,"fromBuffMs":w.buff_at.map(|b|now - b),
            "replaySent":w.fast_sent || w.fallback_sent});
        // There are no request sequence IDs: this can also be an earlier matching input.
        rec!(self, st, "LOTUS_FOLLOWUP_MATCHING_REJECT", data);
    }
    fn replay(self: &Arc<Self>, st: &mut Inner, d: &mut Dispatch, source: &str) {
        let now = self.now();
        let intent = st.client_intent;
        let can_send = self.can_send(st);
        let fast_enabled = st.config.fast_enabled;
        let Some(w) = st.followup.window.as_ref() else {
            return;
        };
        let Some(input) = w.input.clone() else {
            return;
        };
        if !fast_enabled
            || w.buff_at.is_none()
            || w.action_id.is_none()
            || w.accepted_at.is_some()
            || w.superseded
            || !can_send
        {
            return;
        }
        if input.intent != intent || now.saturating_sub(input.at) > 1000 {
            self.followup_clear_input(st, "stale-or-newer-player-intent");
            return;
        }
        let fast = source == "buff-confirmed";
        let w = st.followup.window.as_mut().unwrap();
        if if fast { w.fast_sent } else { w.fallback_sent } {
            return;
        }
        if fast {
            w.fast_sent = true;
        } else {
            w.fallback_sent = true;
        }
        let buff = w.buff_at.unwrap();
        match self.send(d, input.name, input.version, &input.packet) {
            Ok(result) => rec!(self, st, "LOTUS_FOLLOWUP_REPLAY", json!({"source":source,"skillId":input.id,
                "name":input.name,"fromBuffMs":self.now() - buff,"fromInputMs":self.now() - input.at,"forwarded":result})),
            Err(error) => rec!(self, st, "LOTUS_FOLLOWUP_SEND_ERROR", json!({"source":source,"message":format!("{error:#}")})),
        }
    }

    // --- glue (index.js) --------------------------------------------------
    fn refresh_ownership(self: &Arc<Self>, st: &mut Inner, d: &mut Dispatch, reason: &str) {
        let pending = st
            .engine
            .pending
            .as_ref()
            .and_then(|pending| st.config.effects.iter().find(|e| e.key == pending.kind))
            .cloned();
        if pending.is_some_and(|effect| !self.owns_lotus(st, &effect)) {
            st.engine.pending = None;
            st.auto_display_request = None;
            self.followup_reset(st, "lotus-ownership-changed");
        }
        for effect in st.config.effects.clone() {
            if !self.owns_lotus(st, &effect) {
                st.engine.attempts.remove(&effect.key);
            }
        }
        rec!(self, st, "LOTUS_OWNERSHIP", json!({"reason":reason,"skillListSeen":st.lotus_skill_list_seen,
            "premiumListSeen":st.premium_list_seen,"available":st.config.effects.iter()
            .filter(|e| self.owns_lotus(st, e)).map(|e| e.key.clone()).collect::<Vec<_>>()}));
        self.wake(st, d, false);
    }
    fn observe_activity(&self, st: &mut Inner, name: &str, packet: &Value, fake: bool) {
        if st.log_file.is_none() {
            return;
        }
        let now = self.now();
        let entry = json!({"at":now,"name":name,"skill":skill_id(packet),"actionId":packet.get("id"),
            "press":packet.get("press"),"type":packet.get("type"),"fake":fake});
        st.activity.push_back(entry.clone());
        while st.activity.len() > 32
            || st
                .activity
                .front()
                .is_some_and(|e| e["at"].as_u64().unwrap_or(0) + 15000 < now)
        {
            st.activity.pop_front();
        }
        if st.followup.window.is_some()
            || st
                .engine
                .pending
                .as_ref()
                .is_some_and(|pending| now <= pending.until + 2000)
        {
            self.write_record(st, "LOTUS_NEARBY_ACTIVITY", entry);
        }
    }
    fn persist(&self, st: &mut Inner) {
        let Some(character) = st.character.clone() else {
            return;
        };
        let now = self.now();
        let future_ids = |map: &BTreeMap<u32, u64>| -> Map<String, Value> {
            map.iter()
                .filter(|(_, until)| **until > now)
                .map(|(id, until)| (id.to_string(), json!(until)))
                .collect()
        };
        let reuse: Map<String, Value> = st
            .engine
            .reuse
            .iter()
            .filter(|(_, until)| **until > now)
            .map(|(key, until)| (key.clone(), json!(until)))
            .collect();
        st.stored.insert(
            character,
            json!({"buffs":future_ids(&st.engine.buffs),"cooldowns":future_ids(&st.engine.cooldowns),
                "reuse":reuse,"last":st.engine.last,"armed":st.engine.armed,
                "knownCooldowns":st.engine.known_cooldowns}),
        );
        if let Err(error) = store_write(&self.state_file(), &Value::Object(st.stored.clone())) {
            self.runtime
                .record_error(format!("Lotus state save failed: {error:#}"));
        }
    }
    fn clear_removal_timer(&self, st: &mut Inner) {
        self.clear(&mut st.removal_timer);
    }
    fn queue_removal_confirmation(self: &Arc<Self>, st: &mut Inner) {
        self.clear_removal_timer(st);
        if st.pending_removals.is_empty()
            || st.transition_loading
            || self.loading_screen()
            || !self.ingame()
        {
            return;
        }
        let earliest = st.pending_removals.values().copied().min().unwrap();
        let deadline = st.boot_until.max(earliest);
        st.removal_timer = self.set_timer(deadline.saturating_sub(self.now()).max(1), Timer::Removal);
    }
    fn confirm_removals(self: &Arc<Self>, st: &mut Inner, d: &mut Dispatch) {
        self.clear_removal_timer(st);
        if st.transition_loading || self.loading_screen() || !self.ingame() {
            return;
        }
        let now = self.now();
        for (id, deadline) in st.pending_removals.clone() {
            if deadline > now || st.boot_until > now {
                continue;
            }
            let remaining = self.remaining(id);
            st.pending_removals.shift_remove(&id);
            match remaining.filter(|remaining| *remaining > 0.0 && *remaining <= MAX_DURATION) {
                Some(remaining) => {
                    self.engine_buff(st, id, remaining);
                    rec!(self, st, "LOTUS_REMOVAL_REBOUND", json!({"id":id,"remaining":remaining,"source":"native-cache"}));
                }
                None => {
                    self.engine_end(st, id);
                    self.followup_buff_ended(st, id);
                    rec!(self, st, "LOTUS_REMOVAL_CONFIRMED", json!({"id":id}));
                }
            }
        }
        self.persist(st);
        self.queue_removal_confirmation(st);
        self.wake(st, d, false);
    }
    fn update(self: &Arc<Self>, st: &mut Inner, d: &mut Dispatch, name: &str, packet: &Value) {
        if !self.me_game_id(packet, "target") {
            return;
        }
        let Some(id) = u64_field(packet, "id") else {
            return;
        };
        if COSMETIC_AURAS.contains(&id) {
            rec!(self, st, "LOTUS_COSMETIC_AURA", json!({"event":name,"id":id,"duration":packet.get("duration")}));
            return;
        }
        if !st.config.tracks(id) {
            return;
        }
        let id = id as u32;
        rec!(self, st, name, json!({"id":id,"duration":packet.get("duration")}));
        let duration = js_number(&packet["duration"]);
        let now = self.now();
        if name == "S_ABNORMALITY_END" {
            let until = st
                .engine
                .buffs
                .get(&id)
                .or_else(|| st.engine.cooldowns.get(&id))
                .copied()
                .unwrap_or(0);
            // Zone teardown can remove a live buff before the loading event arrives.
            // Preserve its real deadline; an ordinary expiry needs no extra delay.
            if until > now || st.transition_loading || self.loading_screen() {
                if !st.pending_removals.contains_key(&id) {
                    let live = if until > now { until } else { u64::MAX };
                    st.pending_removals
                        .insert(id, live.min(now + REMOVAL_CONFIRM_MS));
                }
                self.followup_reset(st, "lotus-removal-pending");
                rec!(self, st, "LOTUS_REMOVAL_PENDING", json!({"id":id,"until":until}));
                self.queue_removal_confirmation(st);
                self.wake(st, d, false);
            } else {
                self.engine_end(st, id);
                self.wake(st, d, false);
                self.followup_buff_ended(st, id);
            }
        } else if duration.is_finite() && duration > 0.0 && duration <= MAX_DURATION {
            if st.pending_removals.shift_remove(&id).is_some() {
                rec!(self, st, "LOTUS_REMOVAL_REBOUND", json!({"id":id,"remaining":duration,"source":"native-packet"}));
            }
            self.engine_buff(st, id, duration);
            self.wake(st, d, false);
            self.followup_buff(st, id);
            self.queue_removal_confirmation(st);
        }
        self.persist(st);
    }
    fn clear_activity(&self, st: &mut Inner) {
        self.clear(&mut st.activity_timer);
        st.input_until = 0;
        st.input_skill = None;
    }
    fn settle_rejected_input(self: &Arc<Self>, st: &mut Inner, id: Option<u32>) {
        // A refusal can be for an earlier duplicate of the same input. Its real
        // accepted stage may arrive a few milliseconds later in the server batch.
        // Do not inject Lotus into that gap; fresh player input still passes freely.
        self.clear(&mut st.activity_timer);
        let now = self.now();
        st.input_until = st.input_until.min(now + 150);
        let until = st.input_until;
        rec!(self, st, "LOTUS_REJECT_SETTLE", json!({"skill":id,"delayMs":until.saturating_sub(now)}));
        // Node runs a 0 ms timeout after 1 ms.
        st.activity_timer = self.set_timer(until.saturating_sub(now).max(1), Timer::Settle(id, until));
    }
    fn boot(self: &Arc<Self>, st: &mut Inner) {
        self.clear(&mut st.boot_timer);
        st.boot_until = self.now() + 2000;
        st.boot_timer = self.set_timer(2000, Timer::Boot);
    }
    fn sync_native_buffs(self: &Arc<Self>, st: &mut Inner, d: &mut Dispatch) {
        for id in self.model.me.abnormality_ids() {
            if !st.config.tracks(u64::from(id)) {
                continue;
            }
            let Some(remaining) = self
                .remaining(id)
                .filter(|remaining| *remaining > 0.0 && *remaining <= MAX_DURATION)
            else {
                continue;
            };
            if st.pending_removals.shift_remove(&id).is_some() {
                rec!(self, st, "LOTUS_REMOVAL_REBOUND", json!({"id":id,"remaining":remaining,"source":"native-snapshot"}));
            }
            self.engine_buff(st, id, remaining);
            self.wake(st, d, false);
        }
        rec!(self, st, "NATIVE_LOTUS_SNAPSHOT", json!({"state":self.snapshot(st)}));
        self.persist(st);
    }
    fn login(self: &Arc<Self>, st: &mut Inner, server: &Value, player: &Value) {
        self.clear_removal_timer(st);
        st.pending_removals.clear();
        st.transition_loading = self.loading_screen();
        st.seen_server_actions.clear();
        st.client_intent = 0;
        st.consumed_intent = 0;
        st.block_skills.clear();
        st.block_list_seen = false;
        st.manual_block_held = false;
        st.hidden_block_actions.clear();
        st.auto_display_request = None;
        st.hidden_lotus_actions.clear();
        self.followup_reset(st, "login");
        if st.character.is_some() {
            st.premium_slots.clear();
            st.premium_list_seen = false;
            st.lotus_skill_ids.clear();
            st.lotus_skill_list_seen = false;
        }
        st.activity.clear();
        self.engine_reset(st, true);
        self.clear_activity(st);
        st.location = None;
        st.action = None;
        st.action_skill = None;
        st.known_skills.clear();
        for (key, slot) in st.premium_slots.clone() {
            st.engine.premium_reuse.insert(key, slot.ready_at);
        }
        let server = if server.is_null() { &self.fallback_server } else { server };
        let character = format!("{}:{}", js_text(server), js_text(player));
        st.character = Some(character.clone());
        let saved = st.stored.get(&character).cloned().unwrap_or(json!({}));
        let now = self.now();
        let valid_until = |value: &Value| {
            let until = js_number(value);
            (until.is_finite() && until > now as f64).then_some(until as u64)
        };
        for (field, map) in [("buffs", 0), ("cooldowns", 1), ("reuse", 2)] {
            for (id, until) in saved[field].as_object().into_iter().flatten() {
                let Some(until) = valid_until(until) else {
                    continue;
                };
                match map {
                    2 => {
                        st.engine.reuse.insert(id.clone(), until);
                    }
                    _ => {
                        let Ok(id) = id.parse::<u32>() else { continue };
                        if map == 0 {
                            st.engine.buffs.insert(id, until);
                        } else {
                            st.engine.cooldowns.insert(id, until);
                        }
                    }
                }
            }
        }
        let known: Vec<i64> = match saved["knownCooldowns"].as_array() {
            Some(ids) => ids.iter().filter_map(js_int).collect(),
            None => saved["cooldowns"]
                .as_object()
                .into_iter()
                .flatten()
                .filter_map(|(id, _)| id.parse().ok())
                .collect(),
        };
        for id in known {
            if st
                .config
                .effects
                .iter()
                .any(|effect| i64::from(effect.cooldown_id) == id)
            {
                st.engine.known_cooldowns.insert(id as u32);
            }
        }
        st.engine.last = saved["last"]
            .as_str()
            .filter(|last| st.config.effects.iter().any(|e| e.key == *last))
            .map(str::to_owned);
        st.engine.armed = saved["armed"] == true
            || (st.config.enabled && st.config.raw["startOnLogin"] == true);
        st.current_zone = js_int(&self.model.me.snapshot()["zone"]);
        self.boot(st);
    }
    fn pause(self: &Arc<Self>, st: &mut Inner) {
        self.clear_removal_timer(st);
        self.persist(st);
        self.engine_reset(st, false);
        self.clear_activity(st);
        st.location = None;
        st.action = None;
        st.action_skill = None;
        st.auto_display_request = None;
        st.hidden_lotus_actions.clear();
        self.followup_reset(st, "pause");
        st.hidden_block_actions.clear();
        st.manual_block_held = false;
        self.clear(&mut st.boot_timer);
    }
    fn leave(self: &Arc<Self>, st: &mut Inner) {
        self.pause(st);
        st.pending_removals.clear();
        self.engine_reset(st, true);
        st.premium_slots.clear();
        st.seen_server_actions.clear();
        st.premium_list_seen = false;
        st.lotus_skill_ids.clear();
        st.lotus_skill_list_seen = false;
        st.known_skills.clear();
        st.activity.clear();
        st.character = None;
        st.current_zone = None;
    }
    fn zone_changed(self: &Arc<Self>, st: &mut Inner, d: &mut Dispatch, zone: &Value) {
        st.current_zone = js_int(zone);
        if !self.zone_allowed(st) {
            self.followup_reset(st, "outside-dungeon");
        }
        rec!(self, st, "LOTUS_ZONE_CHANGED", json!({"zone":st.current_zone,"dungeon":self.is_dungeon(st),
            "dungeonOnly":st.config.dungeon_only}));
        self.wake(st, d, false);
    }
    fn ready(self: &Arc<Self>, st: &mut Inner, d: &mut Dispatch) {
        self.boot(st);
        self.wake(st, d, false);
    }
    fn signal(self: &Arc<Self>, d: &mut Dispatch, name: &str, args: &Value) {
        let mut guard = self.inner.lock().unwrap();
        let st = &mut *guard;
        if st.closed {
            return;
        }
        match name {
            "game.enter_loading_screen" => {
                st.transition_loading = true;
                self.pause(st);
            }
            "game.leave_loading_screen" => {
                st.transition_loading = false;
                let zone = self.model.me.snapshot()["zone"].clone();
                self.zone_changed(st, d, &zone);
                self.ready(st, d);
            }
            "game.leave_game" => self.leave(st),
            "game.me.die" => self.pause(st),
            "game.me.resurrect" | "game.me.dismount" | "game.contract.end" => self.ready(st, d),
            "game.me.change_zone" => {
                let zone = args.get(0).cloned().unwrap_or(Value::Null);
                self.zone_changed(st, d, &zone);
            }
            _ => {}
        }
    }

    // --- packets ----------------------------------------------------------
    fn on_packet(self: &Arc<Self>, d: &mut Dispatch, hook: Hook, packet: &Value, fake: bool) -> ParsedHookOutcome {
        if self.sending.load(Ordering::Acquire) {
            return ParsedHookOutcome::Pass;
        }
        let mut guard = self.inner.lock().unwrap();
        let st = &mut *guard;
        if st.closed {
            return ParsedHookOutcome::Pass;
        }
        let now = self.now();
        let skill = skill_id(packet);
        match hook {
            Hook::Abnormality(name) => self.update(st, d, name, packet),
            Hook::Cooltime => {
                let cooldown = js_number(&packet["cooldown"]);
                if let Some(effect) = st.config.effect_for_skill(skill).cloned() {
                    if cooldown.is_finite() && cooldown >= 0.0 {
                        rec!(self, st, "SERVER_LOTUS_SKILL_COOLDOWN", json!({"packet":packet}));
                        st.engine
                            .reuse
                            .insert(effect.key.clone(), now + cooldown as u64);
                        self.wake(st, d, false);
                        self.persist(st);
                    }
                }
            }
            Hook::CannotStart => {
                self.observe_activity(st, "S_CANNOT_START_SKILL", packet, fake);
                self.followup_reject(st, d, skill);
                if st.config.effect_for_skill(skill).is_some() {
                    rec!(self, st, "SERVER_LOTUS_REJECT", json!({"packet":packet,
                        "pending":st.engine.pending.as_ref().map(|p|json!({"kind":p.kind,"until":p.until,"manual":p.manual})),
                        "state":self.snapshot(st)}));
                }
                if st.input_skill.is_some() && st.input_skill == skill {
                    self.settle_rejected_input(st, skill);
                }
                if st
                    .auto_display_request
                    .is_some_and(|(id, _)| Some(id) == skill)
                {
                    st.auto_display_request = None;
                }
                self.engine_reject(st, skill);
                self.wake(st, d, false);
            }
            Hook::SystemMessage => {
                let recent = st.followup.window.is_some()
                    || st
                        .engine
                        .pending
                        .as_ref()
                        .is_some_and(|pending| now <= pending.until + 2000);
                if st.log_file.is_some() && recent {
                    let message = packet["message"].as_str().unwrap_or_default().to_owned();
                    let parsed = d
                        .parse_system_message(&message)
                        .ok()
                        .map(|parsed| json!({"id":parsed.id}));
                    rec!(self, st, "SERVER_LOTUS_SYSTEM_MESSAGE", json!({"message":message,"parsed":parsed,
                        "pending":st.engine.pending.as_ref().map(|p|json!({"kind":p.kind,"until":p.until}))}));
                }
            }
            Hook::SkillList => {
                let skills = packet["skills"].as_array().cloned().unwrap_or_default();
                st.block_list_seen = true;
                st.lotus_skill_list_seen = true;
                let active: Vec<u32> = skills
                    .iter()
                    .filter(|skill| skill["active"] == true)
                    .filter_map(|skill| skill["id"].as_u64().and_then(|id| u32::try_from(id).ok()))
                    .collect();
                st.block_skills = active.clone();
                st.known_skills = skills
                    .into_iter()
                    .filter(|skill| {
                        skill["id"]
                            .as_u64()
                            .is_some_and(|id| (60_000_000..70_000_000).contains(&id))
                    })
                    .collect();
                st.lotus_skill_ids = active.into_iter().collect();
                rec!(self, st, "LOTUS_SKILL_LIST", json!({"skills":st.known_skills}));
                self.refresh_ownership(st, d, "server-skill-list");
            }
            Hook::PremiumList => {
                st.premium_list_seen = true;
                st.premium_slots.clear();
                st.engine.premium_reuse.clear();
                for set in packet["sets"].as_array().into_iter().flatten() {
                    for slot in set["inventory"].as_array().into_iter().flatten() {
                        let id = slot["id"].as_u64().and_then(|id| u32::try_from(id).ok());
                        let Some(effect) = (slot["type"] == 3)
                            .then(|| st.config.effect_for_skill(id).cloned())
                            .flatten()
                        else {
                            continue;
                        };
                        let set_id = js_int(&set["id"]).filter(|id| *id >= 0);
                        let slot_id = js_int(&slot["slot"]).filter(|id| *id >= 0);
                        let amount = js_int(&slot["amount"]).filter(|amount| *amount >= -1 && *amount != 0);
                        let (Some(set_id), Some(slot_id), Some(amount)) = (set_id, slot_id, amount) else {
                            continue;
                        };
                        let remaining = js_number(&slot["cooldownRemaining"]);
                        if !remaining.is_finite() || !(0.0..=MAX_DURATION).contains(&remaining) {
                            continue;
                        }
                        let ready_at = now + remaining as u64;
                        st.premium_slots.insert(
                            effect.key.clone(),
                            PremiumSlot {
                                set: set_id,
                                slot: slot_id,
                                id: effect.skill_id,
                                amount,
                                ready_at,
                            },
                        );
                        st.engine.premium_reuse.insert(effect.key, ready_at);
                    }
                }
                rec!(self, st, "LOTUS_PREMIUM_SLOTS", json!({"slots":st.premium_slots.iter().map(|(k,s)|(k.clone(),
                    json!({"set":s.set,"slot":s.slot,"type":3,"id":s.id,"amount":s.amount,"readyAt":s.ready_at}))).collect::<Map<_,_>>(),
                    "reuse":st.engine.premium_reuse}));
                self.refresh_ownership(st, d, "server-premium-list");
            }
            Hook::PremiumNative => {
                if packet["type"] == 3 {
                    let id = packet["id"].as_u64().and_then(|id| u32::try_from(id).ok());
                    let kind = st.config.effect_for_skill(id).map(|e| e.key.clone());
                    if kind.is_some() {
                        st.auto_display_request = None;
                        self.followup_reset(st, "manual-lotus");
                    }
                    rec!(self, st, "CLIENT_PREMIUM_SKILL_INPUT", json!({"packet":packet,"kind":kind,"state":self.snapshot(st)}));
                }
            }
            Hook::PremiumLate => {
                let id = packet["id"].as_u64().and_then(|id| u32::try_from(id).ok());
                if packet["type"] == 3 {
                    if let Some(effect) = st.config.effect_for_skill(id).cloned() {
                        st.auto_display_request = None;
                        self.followup_reset(st, "manual-lotus");
                        rec!(self, st, "LOTUS_MANUAL_PREMIUM_INPUT", json!({"packet":packet,"kind":effect.key}));
                        self.clear_activity(st);
                        st.input_until = now + 2000;
                        st.input_skill = id;
                        st.activity_timer = self.set_timer(2000, Timer::Activity);
                        self.engine_manual(st, id);
                        self.wake(st, d, false);
                    }
                }
                self.followup_clear_input(st, "premium-use");
            }
            Hook::SkillNative(name) => {
                let press = packet.get("press");
                if name == "C_PRESS_SKILL"
                    && block_ids(&self.class()).is_some_and(|ids| skill.is_some_and(|id| ids.contains(&id)))
                {
                    st.manual_block_held = press != Some(&Value::Bool(false));
                    // A real manual block must retain its normal presentation, including
                    // a held continuation of the same native action.
                    st.hidden_block_actions.clear();
                    self.followup_clear_input(st, "manual-block");
                }
                if press != Some(&Value::Bool(false)) {
                    st.client_intent += 1;
                }
                if st.followup.window.is_some()
                    || st.config.enabled && st.engine.armed && st.engine.active_until() <= now
                {
                    rec!(self, st, "LOTUS_PHYSICAL_SKILL_INPUT", json!({"name":name,"skill":skill,"press":press,
                        "intent":st.client_intent,"pendingInput":st.input_skill,
                        "inputRemainingMs":st.input_until.saturating_sub(now)}));
                }
                let lotus = st.config.effect_for_skill(skill).is_some();
                if lotus {
                    st.auto_display_request = None;
                    self.followup_reset(st, "manual-lotus");
                }
                if press == Some(&Value::Bool(false)) {
                    self.followup_cancel_input(st, skill, "physical-release");
                }
                if lotus {
                    rec!(self, st, "CLIENT_LOTUS_INPUT", json!({"name":name,"packet":packet,"state":self.snapshot(st)}));
                }
            }
            Hook::SkillLate(name, version) => {
                self.observe_activity(st, name, packet, fake);
                if st.config.effect_for_skill(skill).is_some() {
                    st.auto_display_request = None;
                    self.followup_reset(st, "manual-lotus");
                    rec!(self, st, "LOTUS_MANUAL_INPUT", json!({"name":name,"packet":packet,"state":self.snapshot(st)}));
                }
                self.followup_input(st, name, version, packet, skill, fake);
                if packet["press"] == false {
                    if st.input_skill.is_some() && st.input_skill == skill {
                        self.clear_activity(st);
                    }
                    self.wake(st, d, false);
                    return ParsedHookOutcome::Pass;
                }
                // A new physical input can intentionally repeat the same skill. It must not
                // be mistaken for a leftover synthetic retry.
                let fresh = st.client_intent > st.consumed_intent;
                st.consumed_intent = st.client_intent;
                // A synthetic retry of an already acknowledged action is not a new intent.
                if fake
                    && !fresh
                    && st.action.is_some()
                    && st.input_skill.is_none()
                    && skill == st.action_skill
                {
                    self.wake(st, d, false);
                    return ParsedHookOutcome::Pass;
                }
                // Repeated retries of the same unanswered input cannot extend its deadline forever.
                if fake
                    && !fresh
                    && st.input_skill.is_some()
                    && st.input_skill == skill
                    && st.input_until > now
                {
                    self.wake(st, d, false);
                    return ParsedHookOutcome::Pass;
                }
                self.clear_activity(st);
                st.input_until = now + 2000;
                st.input_skill = skill;
                st.activity_timer = self.set_timer(2000, Timer::Activity);
                if st.config.effect_for_skill(skill).is_some() {
                    self.engine_manual(st, skill);
                }
                self.wake(st, d, false);
            }
            Hook::StageNative => {
                if !self.me_game_id(packet, "gameId") {
                    return ParsedHookOutcome::Pass;
                }
                let Some(action_id) = u64_field(packet, "id") else {
                    return ParsedHookOutcome::Pass;
                };
                let already = st.seen_server_actions.contains(&action_id);
                st.seen_server_actions.insert(action_id);
                if st.seen_server_actions.len() > 64 {
                    st.seen_server_actions.shift_remove_index(0);
                }
                self.observe_activity(st, "S_ACTION_STAGE", packet, fake);
                st.location = Some(packet["loc"].clone());
                st.facing = packet["w"].clone();
                st.action = Some(action_id);
                st.action_skill = skill;
                if self.block_stage(st, skill, action_id, already) {
                    rec!(self, st, "SERVER_LOTUS_BLOCK_STAGE", json!({"packet":packet}));
                    let hide = st
                        .followup
                        .window
                        .as_ref()
                        .and_then(|w| w.block.as_ref())
                        .is_some_and(|block| block.hide);
                    if st.config.hide_auto_animation && hide {
                        st.hidden_block_actions.insert(action_id, skill);
                        if st.hidden_block_actions.len() > 16 {
                            st.hidden_block_actions.shift_remove_index(0);
                        }
                    }
                } else {
                    self.followup_stage(st, skill, action_id, already, &packet["skill"]);
                }
                if st.config.effect_for_skill(skill).is_some() {
                    rec!(self, st, "SERVER_LOTUS_ACTION_STAGE", json!({"packet":packet}));
                }
                let matches_input = st.input_skill.is_some() && !already && st.input_skill == skill;
                if matches_input || st.input_until <= now {
                    self.clear_activity(st);
                }
                self.wake(st, d, false);
            }
            Hook::EndNative => {
                if !self.me_game_id(packet, "gameId") {
                    return ParsedHookOutcome::Pass;
                }
                let Some(action_id) = u64_field(packet, "id") else {
                    return ParsedHookOutcome::Pass;
                };
                self.observe_activity(st, "S_ACTION_END", packet, fake);
                if st.config.effect_for_skill(skill).is_some() {
                    rec!(self, st, "SERVER_LOTUS_ACTION_END", json!({"packet":packet}));
                }
                let current_ended = st.action == Some(action_id);
                if current_ended {
                    st.action = None;
                    st.action_skill = None;
                }
                st.location = Some(packet["loc"].clone());
                st.facing = packet["w"].clone();
                if self.block_end(st, d, skill, action_id) {
                    rec!(self, st, "SERVER_LOTUS_BLOCK_END", json!({"packet":packet}));
                } else {
                    let kind = js_int(&packet["type"]).unwrap_or(0);
                    self.followup_end(st, d, skill, action_id, kind);
                }
                // Fake client animation ends and older action ends never create a free slot.
                if current_ended
                    && st.engine.armed
                    && st.config.enabled
                    && st.engine.active_until() <= now
                    && st.engine.pending_until() <= now
                    && self
                        .desired(st)
                        .is_some_and(|effect| st.engine.ready_at(&effect) <= now)
                {
                    rec!(self, st, "LOTUS_COMBAT_OPPORTUNITY", json!({"actionId":action_id,"skill":skill,
                        "pendingInput":st.input_skill,"inputRemainingMs":st.input_until.saturating_sub(now)}));
                }
                self.wake(st, d, current_ended);
            }
            Hook::StagePresentation => {
                if !self.me_game_id(packet, "gameId") {
                    return ParsedHookOutcome::Pass;
                }
                let action_id = u64_field(packet, "id").unwrap_or(u64::MAX);
                if st.hidden_block_actions.get(&action_id) == Some(&skill) {
                    return ParsedHookOutcome::Silenced;
                }
                let Some(id) = skill.filter(|id| st.config.effect_for_skill(Some(*id)).is_some()) else {
                    return ParsedHookOutcome::Pass;
                };
                if st.hidden_lotus_actions.get(&action_id) == Some(&id) {
                    return ParsedHookOutcome::Silenced;
                }
                if !st.config.hide_auto_animation
                    || !st
                        .auto_display_request
                        .is_some_and(|(skill, until)| skill == id && now <= until)
                {
                    return ParsedHookOutcome::Pass;
                }
                st.auto_display_request = None;
                st.hidden_lotus_actions.insert(action_id, id);
                if st.hidden_lotus_actions.len() > 16 {
                    st.hidden_lotus_actions.shift_remove_index(0);
                }
                let class = self.class();
                rec!(self, st, "LOTUS_AUTO_ANIMATION_HIDDEN", json!({"actionId":action_id,"skillId":id,"class":class}));
                return ParsedHookOutcome::Silenced;
            }
            Hook::EndPresentation => {
                let action_id = u64_field(packet, "id").unwrap_or(u64::MAX);
                let mine = self.me_game_id(packet, "gameId");
                if mine && st.hidden_block_actions.get(&action_id) == Some(&skill) {
                    st.hidden_block_actions.shift_remove(&action_id);
                    return ParsedHookOutcome::Silenced;
                }
                if !mine || skill.is_none() || st.hidden_lotus_actions.get(&action_id) != skill.as_ref() {
                    return ParsedHookOutcome::Pass;
                }
                st.hidden_lotus_actions.shift_remove(&action_id);
                rec!(self, st, "LOTUS_AUTO_ANIMATION_END_HIDDEN", json!({"actionId":action_id,"skillId":skill}));
                return ParsedHookOutcome::Silenced;
            }
            Hook::CancelLate => {
                self.observe_activity(st, "C_CANCEL_SKILL", packet, fake);
                if st.followup.window.as_ref().is_some_and(|w| Some(w.lotus_id) == skill) {
                    self.followup_reset(st, "external-lotus-cancel");
                } else {
                    self.followup_cancel_input(st, skill, "skill-cancelled");
                }
            }
            Hook::UseItem => self.followup_clear_input(st, "item-use"),
            Hook::Location => {
                st.location = Some(packet["loc"].clone());
                st.facing = packet["w"].clone();
                self.wake(st, d, false);
            }
            Hook::Login => {
                let (server, player) = (packet["serverId"].clone(), packet["playerId"].clone());
                self.login(st, &server, &player);
            }
            Hook::SpawnMe => {
                st.action = None;
                st.action_skill = None;
                st.location = Some(packet["loc"].clone());
                st.facing = packet["w"].clone();
                self.wake(st, d, false);
            }
        }
        ParsedHookOutcome::Pass
    }
    fn on_event(self: &Arc<Self>, d: &mut Dispatch, name: &str) {
        if self.sending.load(Ordering::Acquire) {
            return;
        }
        let mut guard = self.inner.lock().unwrap();
        let st = &mut *guard;
        if st.closed {
            return;
        }
        match name {
            "S_LOAD_TOPO" => {
                st.transition_loading = true;
                self.pause(st);
            }
            "S_PREMIUM_SLOT_OFF" => {
                st.premium_slots.clear();
                st.engine.premium_reuse.clear();
                st.premium_list_seen = false;
                rec!(self, st, "LOTUS_PREMIUM_SLOTS_OFF");
                self.refresh_ownership(st, d, "premium-slots-off");
            }
            _ => {}
        }
    }

    // --- commands ---------------------------------------------------------
    fn reason(&self) -> &'static str {
        "Command lotus is in use by another module. Automatic Lotus is paused. Disable the conflicting module, then use /8 lotuscycle on or /8 lotuscycle reload."
    }
    fn owner_report(&self, runtime: &Runtime) -> Vec<String> {
        match runtime.command_owner("lotus") {
            None => vec!["Command lotus is currently free. Use /8 lotuscycle on or reload to acquire it.".into()],
            Some(module) => vec![format!(
                "Command lotus owner candidate: {module} | ID {module} | folder {module}"
            )],
        }
    }
    fn register_alias(self: &Arc<Self>, runtime: &mut Runtime) -> bool {
        let weak = Arc::downgrade(self);
        runtime
            .register_command(&self.owner, &["lotus"], move |runtime, dispatch, args| {
                if let Some(this) = weak.upgrade() {
                    this.command(runtime, dispatch, args)?;
                }
                Ok(Value::Null)
            })
            .is_ok()
    }
    fn command(self: &Arc<Self>, runtime: &mut Runtime, d: &mut Dispatch, args: &[String]) -> Result<()> {
        let command = args
            .first()
            .map(|command| command.to_lowercase())
            .unwrap_or_else(|| "status".into());
        let value = args.get(1).map(|value| value.to_lowercase()).unwrap_or_default();
        let mut messages: Vec<String> = vec![];
        {
            let mut guard = self.inner.lock().unwrap();
            let st = &mut *guard;
            if matches!(command.as_str(), "on" | "reload") && !st.alias_owned {
                st.alias_owned = self.register_alias(runtime);
                if !st.alias_owned {
                    messages.push(self.reason().into());
                    messages.extend(self.owner_report(runtime));
                }
            }
            if messages.is_empty() {
                self.run_command(st, d, runtime, &command, &value, &mut messages);
            }
        }
        for message in messages {
            self.chat.message(d, Some(&self.prefix), &message)?;
        }
        Ok(())
    }
    fn save_config(&self, config: &Config) -> Result<()> {
        store_write(&self.config_file(), &config.value())
    }
    fn run_command(
        self: &Arc<Self>,
        st: &mut Inner,
        d: &mut Dispatch,
        runtime: &Runtime,
        command: &str,
        value: &str,
        messages: &mut Vec<String>,
    ) {
        let now = self.now();
        match command {
            "on" | "off" => {
                st.config.enabled = command == "on";
                st.config.raw["startOnLogin"] = json!(st.config.enabled);
                if !st.config.enabled {
                    self.followup_reset(st, "disabled");
                }
                if st.config.enabled {
                    self.sync_native_buffs(st, d);
                    st.engine.armed = true;
                    st.engine.attempts.clear();
                }
                match self.save_config(&st.config) {
                    Ok(()) => {
                        self.persist(st);
                        self.wake(st, d, false);
                        rec!(self, st, "CYCLE_COMMAND", json!({"command":command,"state":self.snapshot(st)}));
                        messages.push(command.to_uppercase());
                    }
                    Err(error) => messages.push(format!("{error:#}")),
                }
            }
            "dg" => {
                if value == "status" {
                    messages.push(self.dungeon_status(st));
                    return;
                }
                if !matches!(value, "" | "on" | "off") {
                    messages.push("lotuscycle dg [on/off/status]".into());
                    return;
                }
                let mut next = st.config.clone();
                next.dungeon_only = if value.is_empty() {
                    !st.config.dungeon_only
                } else {
                    value == "on"
                };
                match self.save_config(&next) {
                    Ok(()) => {
                        st.config = next;
                        if st.config.enabled && st.config.dungeon_only {
                            st.engine.armed = true;
                            self.sync_native_buffs(st, d);
                        }
                        if !self.zone_allowed(st) {
                            self.followup_reset(st, "outside-dungeon");
                        }
                        self.wake(st, d, false);
                        rec!(self, st, "DUNGEON_MODE_COMMAND", json!({"enabled":st.config.dungeon_only,"state":self.snapshot(st)}));
                        messages.push(format!(
                            "Dungeon only {}. {}",
                            if st.config.dungeon_only { "ON" } else { "OFF" },
                            if st.config.dungeon_only {
                                "Automatic Lotus runs only in listed dungeons."
                            } else {
                                "Automatic Lotus runs in all zones."
                            }
                        ));
                    }
                    Err(error) => messages.push(format!("{error:#}")),
                }
            }
            "fast" => {
                if !matches!(value, "on" | "off") {
                    messages.push("lotuscycle fast on/off".into());
                    return;
                }
                st.config.fast_enabled = value == "on";
                if !st.config.fast_enabled {
                    self.followup_reset(st, "fast-disabled");
                }
                match self.save_config(&st.config) {
                    Ok(()) => {
                        rec!(self, st, "FAST_TRANSITION_COMMAND", json!({"enabled":st.config.fast_enabled}));
                        messages.push(format!(
                            "Post-blessing skill retry {}.",
                            if st.config.fast_enabled { "ON" } else { "OFF" }
                        ));
                    }
                    Err(error) => messages.push(format!("{error:#}")),
                }
            }
            "cancel" => {
                if !matches!(value, "on" | "off") {
                    messages.push("lotuscycle cancel on/off".into());
                    return;
                }
                st.config.cancel_after_buff = value == "on";
                self.followup_reset(st, "cancel-setting-changed");
                match self.save_config(&st.config) {
                    Ok(()) => {
                        rec!(self, st, "BUFF_CANCEL_COMMAND", json!({"enabled":st.config.cancel_after_buff}));
                        messages.push(format!(
                            "Post-blessing Lotus cancel {}.",
                            if st.config.cancel_after_buff { "ON (experimental)" } else { "OFF" }
                        ));
                    }
                    Err(error) => messages.push(format!("{error:#}")),
                }
            }
            "animation" => {
                if !matches!(value, "on" | "off") {
                    messages.push("lotuscycle animation on/off (on = hide automatic animation)".into());
                    return;
                }
                st.config.hide_auto_animation = value == "on";
                st.auto_display_request = None;
                match self.save_config(&st.config) {
                    Ok(()) => {
                        rec!(self, st, "ANIMATION_COMMAND", json!({"hidden":st.config.hide_auto_animation}));
                        messages.push(format!(
                            "Automatic Lotus animation {}.",
                            if st.config.hide_auto_animation { "hidden" } else { "normal" }
                        ));
                    }
                    Err(error) => messages.push(format!("{error:#}")),
                }
            }
            "reload" => {
                let fallback: Value = serde_json::from_str(DEFAULT_CONFIG).expect("Compiled Lotus defaults");
                let mut warnings = vec![];
                match store_read(&self.config_file(), &fallback, validate_config, Config::value, false, &mut warnings) {
                    Ok(config) => {
                        st.config = config;
                        self.followup_reset(st, "config-reloaded");
                        let effects = st.config.effects.clone();
                        let stale: Vec<String> = st
                            .premium_slots
                            .iter()
                            .filter(|(key, slot)| {
                                !effects.iter().any(|effect| &effect.key == *key && effect.skill_id == slot.id)
                            })
                            .map(|(key, _)| key.clone())
                            .collect();
                        for key in stale {
                            st.premium_slots.remove(&key);
                            st.engine.premium_reuse.remove(&key);
                        }
                        if st.config.enabled && st.config.dungeon_only {
                            st.engine.armed = true;
                        }
                        self.sync_native_buffs(st, d);
                        self.refresh_ownership(st, d, "config-reloaded");
                        messages.push("Configuration reloaded.".into());
                    }
                    Err(error) => messages.push(format!("{error:#}")),
                }
            }
            "log" => {
                if st.log_file.is_some() {
                    rec!(self, st, "SESSION_END");
                    st.log_file = None;
                    messages.push("Log OFF.".into());
                } else {
                    let folder = self.dir.join("logs");
                    match fs::create_dir_all(&folder) {
                        Ok(()) => {
                            st.log_file = Some(folder.join(format!("lotus-cycle-{}.jsonl", iso_stamp())));
                            let config = st.config.value();
                            rec!(self, st, "SESSION_START", json!({"config":config,"state":self.snapshot(st)}));
                            messages.push("Log ON.".into());
                        }
                        Err(error) => messages.push(error.to_string()),
                    }
                }
            }
            "owner" => messages.extend(self.owner_report(runtime)),
            "status" => {
                rec!(self, st, "STATUS_QUERY", json!({"state":self.snapshot(st)}));
                if !st.alias_owned {
                    messages.push(self.reason().into());
                    messages.extend(self.owner_report(runtime));
                }
                let cfg = &st.config;
                messages.push(format!(
                    "{} | cycle {} | automatic animation {}",
                    if !st.alias_owned {
                        "PAUSED (command conflict)"
                    } else if cfg.enabled {
                        "ON"
                    } else {
                        "OFF"
                    },
                    if st.engine.armed { "armed" } else { "waiting for a real blessing or lotuscycle on" },
                    if cfg.hide_auto_animation { "hidden" } else { "normal" }
                ));
                messages.push(self.dungeon_status(st));
                messages.push(format!(
                    "Post-blessing retry {} | delay {}ms",
                    if cfg.fast_enabled { "ON" } else { "OFF" },
                    cfg.fast_delay_ms
                ));
                messages.push(format!(
                    "Lotus cancel {} | type {}",
                    if cfg.cancel_after_buff { "ON (experimental)" } else { "OFF" },
                    cfg.cancel_type
                ));
                messages.push(format!(
                    "Block cancel {} | {} | delay {}ms",
                    if cfg.block_enabled { "ON" } else { "OFF" },
                    self.block_route(st).map_or_else(|| "native cancel route".to_owned(), |route| route.class),
                    cfg.block_delay_ms
                ));
                for effect in &cfg.effects {
                    let buff = st.engine.buffs.get(&effect.buff_id).copied().unwrap_or(0);
                    let recharge = if st.engine.known_cooldowns.contains(&effect.cooldown_id) {
                        format!("{}s", ceil_seconds(st.engine.ready_at(effect) as i128 - now as i128))
                    } else {
                        "unknown".into()
                    };
                    messages.push(format!(
                        "{}: {} | buff {}s | recharge {} | attempts {} | route {}",
                        effect.key,
                        self.ownership_state(st, effect),
                        ceil_seconds(buff as i128 - now as i128),
                        recharge,
                        st.engine.attempts.get(&effect.key).copied().unwrap_or(0),
                        if st.premium_slots.contains_key(&effect.key) { "premium slot" } else { "direct skill" }
                    ));
                }
            }
            _ => messages.push("lotuscycle on/off/status/owner/reload/log | lotuscycle dg [on/off/status] | lotuscycle animation on/off | lotuscycle fast on/off | lotuscycle cancel on/off".into()),
        }
    }
    fn dungeon_status(&self, st: &Inner) -> String {
        format!(
            "Dungeon only {} | zone {} | {}",
            if st.config.dungeon_only { "ON" } else { "OFF" },
            st.current_zone
                .map_or_else(|| "unknown".to_owned(), |zone| zone.to_string()),
            if self.zone_allowed(st) {
                "allowed"
            } else {
                "paused outside dungeon"
            }
        )
    }
    fn close(&self) {
        let mut guard = self.inner.lock().unwrap();
        let st = &mut *guard;
        if st.closed {
            return;
        }
        self.clear_removal_timer(st);
        st.pending_removals.clear();
        self.persist(st);
        self.engine_reset(st, true);
        self.clear_activity(st);
        self.clear(&mut st.boot_timer);
        st.auto_display_request = None;
        st.hidden_lotus_actions.clear();
        self.followup_reset(st, "unload");
        st.hidden_block_actions.clear();
        rec!(self, st, "MODULE_UNLOAD");
        st.log_file = None;
        st.closed = true;
    }
}

#[derive(Clone, Copy)]
enum Hook {
    Abnormality(&'static str),
    Cooltime,
    CannotStart,
    SystemMessage,
    SkillList,
    PremiumList,
    PremiumNative,
    PremiumLate,
    SkillNative(&'static str),
    SkillLate(&'static str, u32),
    StageNative,
    EndNative,
    StagePresentation,
    EndPresentation,
    CancelLate,
    UseItem,
    Location,
    Login,
    SpawnMe,
}

fn options(order: f64, fake: Option<bool>, silenced: Option<bool>) -> HookOptions {
    HookOptions {
        order,
        filter: HookFilter {
            fake,
            incoming: None,
            modified: None,
            silenced,
        },
        once: false,
    }
}

pub(crate) fn install(
    root: &Path,
    runtime: &mut Runtime,
    owner: &Owner,
    dispatch: &mut Dispatch,
    chat: Arc<Chat>,
    clock: Millis,
    services: &Services,
) -> Result<Port> {
    let model = services
        .model
        .clone()
        .context("Lotus Cycle requires native game state")?;
    model.initialize(dispatch, "me.abnormalities")?;
    model.initialize(dispatch, "contract")?;
    let dir = root.join("modules").join(ID);
    let fallback: Value = serde_json::from_str(DEFAULT_CONFIG).expect("Compiled Lotus defaults");
    let mut warnings = vec![];
    let config = store_read(
        &dir.join("config.json"),
        &fallback,
        validate_config,
        Config::value,
        true,
        &mut warnings,
    )?;
    let stored = store_read(
        &dir.join("state.json"),
        &json!({}),
        validate_state,
        Value::clone,
        true,
        &mut warnings,
    )?;
    let prefix = services
        .labels
        .get(ID)
        .filter(|label| !label.is_empty())
        .cloned()
        .unwrap_or_else(|| "Lotus Cycle".into());
    let fallback_server = services
        .client
        .as_ref()
        .map(|client| client.server_id.clone())
        .unwrap_or(Value::Null);
    let this = Arc::new(Lotus {
        inner: Mutex::new(Inner {
            config,
            stored: stored.as_object().cloned().unwrap_or_default(),
            character: None,
            current_zone: js_int(&model.me.snapshot()["zone"]),
            location: None,
            facing: json!(0),
            action: None,
            input_until: 0,
            input_skill: None,
            activity_timer: None,
            boot_timer: None,
            boot_until: 0,
            log_file: None,
            action_skill: None,
            known_skills: vec![],
            client_intent: 0,
            consumed_intent: 0,
            auto_display_request: None,
            block_skills: vec![],
            block_list_seen: false,
            manual_block_held: false,
            hidden_block_actions: IndexMap::new(),
            transition_loading: services.game.snapshot().loading,
            removal_timer: None,
            pending_removals: IndexMap::new(),
            hidden_lotus_actions: IndexMap::new(),
            premium_slots: BTreeMap::new(),
            activity: VecDeque::new(),
            seen_server_actions: IndexSet::new(),
            premium_list_seen: false,
            lotus_skill_list_seen: false,
            lotus_skill_ids: HashSet::new(),
            engine: Cycle::default(),
            followup: Followup::default(),
            alias_owned: false,
            closed: false,
        }),
        sending: AtomicBool::new(false),
        runtime: runtime.clone(),
        owner: owner.clone(),
        model: model.clone(),
        game: services.game.clone(),
        clock,
        chat: chat.clone(),
        prefix: prefix.clone(),
        dir,
        fallback_server,
        settings_bank: services.settings.clone(),
        last_config_rev: AtomicU64::new(services.settings.mod_config_revision(ID)),
    });
    // Reserve the unique command before any hooks; never evict another owner.
    let weak = Arc::downgrade(&this);
    runtime.register_command(owner, &["lotuscycle"], move |runtime, dispatch, args| {
        if let Some(this) = weak.upgrade() {
            this.command(runtime, dispatch, args)?;
        }
        Ok(Value::Null)
    })?;
    let alias = this.register_alias(runtime);
    this.inner.lock().unwrap().alias_owned = alias;
    for warning in warnings {
        chat.message(dispatch, Some(&prefix), &warning)?;
    }

    let native = options(NATIVE_ORDER, Some(false), None);
    let late = options(LATE_ORDER, None, Some(false));
    let presentation = options(PRESENTATION_ORDER, Some(false), Some(false));
    let default = HookOptions::default();
    let abnormality_begin = if dispatch.major_patch_version <= 106 { 4 } else { 5 };
    let login_version = if dispatch.major_patch_version >= 114 { 15 } else { 14 };
    let mut hooks: Vec<(&'static str, u32, HookOptions, Hook)> = vec![
        ("S_ABNORMALITY_BEGIN", abnormality_begin, native, Hook::Abnormality("S_ABNORMALITY_BEGIN")),
        ("S_ABNORMALITY_REFRESH", 2, native, Hook::Abnormality("S_ABNORMALITY_REFRESH")),
        ("S_ABNORMALITY_END", 1, native, Hook::Abnormality("S_ABNORMALITY_END")),
        ("S_START_COOLTIME_SKILL", 3, native, Hook::Cooltime),
        ("S_CANNOT_START_SKILL", 4, native, Hook::CannotStart),
        ("S_SYSTEM_MESSAGE", 1, native, Hook::SystemMessage),
        ("S_SKILL_LIST", 2, native, Hook::SkillList),
        ("S_PREMIUM_SLOT_DATALIST", 2, native, Hook::PremiumList),
    ];
    hooks.push(("C_USE_PREMIUM_SLOT", 1, native, Hook::PremiumNative));
    hooks.push(("C_USE_PREMIUM_SLOT", 1, late, Hook::PremiumLate));
    for (name, version) in [
        ("C_START_SKILL", 7),
        ("C_START_TARGETED_SKILL", 7),
        ("C_START_INSTANCE_SKILL", 7),
        ("C_PRESS_SKILL", 4),
    ] {
        hooks.push((name, version, native, Hook::SkillNative(name)));
        hooks.push((name, version, late, Hook::SkillLate(name, version)));
    }
    hooks.extend([
        ("S_ACTION_STAGE", 9, native, Hook::StageNative),
        ("S_ACTION_END", 5, native, Hook::EndNative),
        ("S_ACTION_STAGE", 9, presentation, Hook::StagePresentation),
        ("S_ACTION_END", 5, presentation, Hook::EndPresentation),
        ("C_CANCEL_SKILL", 3, late, Hook::CancelLate),
        ("C_USE_ITEM", 3, late, Hook::UseItem),
        ("C_PLAYER_LOCATION", 5, default, Hook::Location),
        ("S_LOGIN", login_version, default, Hook::Login),
        ("S_SPAWN_ME", 3, default, Hook::SpawnMe),
    ]);
    for (name, version, options, hook) in hooks {
        let weak = Arc::downgrade(&this);
        if matches!(
            hook,
            Hook::Abnormality(_)
                | Hook::StageNative
                | Hook::EndNative
                | Hook::StagePresentation
                | Hook::EndPresentation
                | Hook::Location
        ) {
            let layout = dispatch.flat_layout(name, Some(version)).ok().flatten();
            let f_target = layout.as_ref().and_then(|l| l.field("target"));
            let f_game_id = layout.as_ref().and_then(|l| l.field("gameId"));
            let f_loc = layout.as_ref().and_then(|l| l.field("loc"));
            let f_w = layout.as_ref().and_then(|l| l.field("w"));
            runtime.hook_lazy_readonly(
                owner,
                dispatch,
                name,
                version,
                options,
                move |dispatch, view, _, meta| {
                    let Some(this) = weak.upgrade() else {
                        return None;
                    };
                    if this.sending.load(Ordering::Acquire) {
                        return None;
                    }
                    if let Some(reader) = view.flat() {
                        match hook {
                            Hook::Abnormality(_) => {
                                if let Some(ft) = f_target {
                                    if !this.model.me.is(reader.read_u64(ft).unwrap_or(0)) {
                                        return None;
                                    }
                                }
                            }
                            Hook::StageNative
                            | Hook::EndNative
                            | Hook::StagePresentation
                            | Hook::EndPresentation => {
                                if let Some(fg) = f_game_id {
                                    if !this.model.me.is(reader.read_u64(fg).unwrap_or(0)) {
                                        return None;
                                    }
                                }
                            }
                            Hook::Location => {
                                if let (Some(fl), Some(fw)) = (f_loc, f_w) {
                                    let loc =
                                        reader.read_field(fl).map(|v| game_model::value(&v));
                                    let facing = reader
                                        .read_field(fw)
                                        .map(|v| game_model::value(&v))
                                        .unwrap_or(Value::Null);
                                    let mut guard = this.inner.lock().unwrap();
                                    let st = &mut *guard;
                                    if !st.closed {
                                        st.location = loc;
                                        st.facing = facing;
                                        this.wake(st, dispatch, false);
                                    }
                                    return None;
                                }
                            }
                            _ => {}
                        }
                    }
                    let Ok(fields) = view.parsed(dispatch) else {
                        return None;
                    };
                    let packet = Value::Object(game_model::packet(fields));
                    match this.on_packet(dispatch, hook, &packet, meta.fake) {
                        ParsedHookOutcome::Silenced => Some(false),
                        _ => None,
                    }
                },
            )?;
            continue;
        }
        runtime.hook_parsed(owner, dispatch, name, version, options, move |dispatch, fields, _, meta| {
            let Some(this) = weak.upgrade() else {
                return ParsedHookOutcome::Pass;
            };
            if this.sending.load(Ordering::Acquire) {
                return ParsedHookOutcome::Pass;
            }
            let packet = Value::Object(game_model::packet(fields));
            this.on_packet(dispatch, hook, &packet, meta.fake)
        })?;
    }
    for (name, options) in [
        ("S_LOAD_TOPO", native),
        ("S_PREMIUM_SLOT_OFF", default),
    ] {
        let weak = Arc::downgrade(&this);
        runtime.hook_event(owner, dispatch, name, options, move |dispatch, _| {
            if let Some(this) = weak.upgrade() {
                this.on_event(dispatch, name);
            }
            None
        })?;
    }
    for signal in [
        "game.enter_loading_screen",
        "game.leave_loading_screen",
        "game.leave_game",
        "game.me.die",
        "game.me.resurrect",
        "game.me.dismount",
        "game.contract.end",
        "game.me.change_zone",
    ] {
        let weak = Arc::downgrade(&this);
        runtime.on(owner, signal, false, move |runtime, dispatch, args| {
            let Some(this) = weak.upgrade() else {
                return Ok(());
            };
            if this.sending.load(Ordering::Acquire) {
                // Another module reacted to one of our sends; handle it afterwards.
                let args = args.clone();
                let later = Arc::downgrade(&this);
                runtime.defer(&this.owner, move |_, dispatch, _| {
                    if let Some(this) = later.upgrade() {
                        this.signal(dispatch, signal, &args);
                    }
                    Ok(())
                })?;
                return Ok(());
            }
            this.signal(dispatch, signal, args);
            Ok(())
        })?;
    }
    {
        let me = model.me.snapshot();
        if this.ingame() && model.me.is(me["gameId"].as_u64().unwrap_or(0)) && !me["playerId"].is_null() {
            let server = model.me.server_id.lock().unwrap().clone();
            let mut guard = this.inner.lock().unwrap();
            this.login(&mut guard, &server, &me["playerId"]);
        }
    }
    let closer = this.clone();
    let polled = this.clone();
    Ok(Port {
        owner: owner.clone(),
        settings: None,
        save: false,
        cleanup: Some(Arc::new(move || closer.close())),
        poll: Some(Arc::new(move |dispatch| {
            let rev = polled.settings_bank.mod_config_revision(ID);
            if polled.last_config_rev.swap(rev, Ordering::AcqRel) != rev {
                let fallback: Value =
                    serde_json::from_str(DEFAULT_CONFIG).expect("Compiled Lotus defaults");
                let mut warnings = vec![];
                let config = store_read(
                    &polled.config_file(),
                    &fallback,
                    validate_config,
                    Config::value,
                    false,
                    &mut warnings,
                )?;
                let mut st = polled.inner.lock().unwrap();
                st.config = config;
                polled.followup_reset(&mut st, "config-reloaded");
                let effects = st.config.effects.clone();
                let stale: Vec<String> = st
                    .premium_slots
                    .iter()
                    .filter(|(key, slot)| {
                        !effects
                            .iter()
                            .any(|effect| &effect.key == *key && effect.skill_id == slot.id)
                    })
                    .map(|(key, _)| key.clone())
                    .collect();
                for key in stale {
                    st.premium_slots.remove(&key);
                    st.engine.premium_reuse.remove(&key);
                }
                if st.config.enabled && st.config.dungeon_only {
                    st.engine.armed = true;
                }
                polled.sync_native_buffs(&mut st, dispatch);
                polled.refresh_ownership(&mut st, dispatch, "config-reloaded");
            }
            Ok(())
        })),
        save_state: None,
        restore_state: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn defaults() -> Value {
        serde_json::from_str(DEFAULT_CONFIG).unwrap()
    }
    #[test]
    fn default_config_matches_original_validation() {
        let config = validate_config(defaults()).unwrap();
        assert!(config.enabled && config.hide_auto_animation && !config.dungeon_only);
        assert_eq!(config.first, "moon");
        assert_eq!((config.acknowledgement_ms, config.retry_delay_ms), (1200, 750));
        assert_eq!((config.fast_delay_ms, config.block_delay_ms), (0, 100));
        assert_eq!(
            config.effects,
            vec![
                Effect { key: "moon".into(), skill_id: 60401323, buff_id: 97950020, cooldown_id: 97950021 },
                Effect { key: "star".into(), skill_id: 61401324, buff_id: 99950020, cooldown_id: 99950021 },
            ]
        );
    }
    #[test]
    fn old_configs_gain_defaults_and_lose_attempt_cap() {
        let mut data = defaults();
        let object = data.as_object_mut().unwrap();
        object.remove("fastTransition");
        object.remove("hideAutoAnimation");
        object.remove("dungeonOnly");
        object.insert("maxAttempts".into(), json!(3));
        object.insert("custom".into(), json!("keep"));
        let config = validate_config(data).unwrap();
        let saved = config.value();
        assert!(saved.get("maxAttempts").is_none());
        assert_eq!(saved["custom"], "keep");
        assert_eq!(saved["fastTransition"], json!({"enabled":true,"delayAfterBuffMs":0,"cancelAfterBuff":true,
            "cancelType":0,"blockCancel":{"enabled":true,"delayAfterBuffMs":100}}));
        assert_eq!(saved["hideAutoAnimation"], true);
        assert_eq!(saved["dungeonOnly"], false);
    }
    #[test]
    fn invalid_configs_are_rejected_like_the_original() {
        for (path, value, message) in [
            ("/enabled", json!("yes"), "Invalid Lotus Cycle config."),
            ("/first", json!("sun"), "Invalid Lotus Cycle config."),
            ("/effects/1/key", json!("moon"), "Invalid Lotus keys."),
            ("/effects/1/buffId", json!(97950020), "Invalid/duplicate Lotus ID."),
            ("/effects/0/skillId", json!(0), "Invalid/duplicate Lotus ID."),
            ("/acknowledgementMs", json!(499), "Invalid acknowledgementMs."),
            ("/retryDelayMs", json!(5001), "Invalid retryDelayMs."),
            ("/dungeonOnly", json!(1), "Invalid dungeonOnly."),
            ("/fastTransition/blockCancel/delayAfterBuffMs", json!(401), "Invalid blockCancel settings."),
            ("/fastTransition/cancelType", json!(-1), "Invalid fastTransition settings."),
        ] {
            let mut data = defaults();
            *data.pointer_mut(path).unwrap() = value;
            assert_eq!(validate_config(data).unwrap_err().to_string(), message, "{path}");
        }
    }
    #[test]
    fn store_decodes_utf16_and_recovers_invalid_state_from_last_good() {
        let dir = tempfile::tempdir().unwrap();
        let config = dir.path().join("config.json");
        let text = serde_json::to_string(&defaults()).unwrap();
        let mut utf16 = vec![0xff, 0xfe];
        utf16.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
        fs::write(&config, utf16).unwrap();
        let mut warnings = vec![];
        let loaded = store_read(&config, &defaults(), validate_config, Config::value, false, &mut warnings).unwrap();
        assert_eq!(loaded.first, "moon");
        let state = dir.path().join("state.json");
        store_write(&state, &json!({"1:2":{"buffs":{"97950020":5},"armed":true}})).unwrap();
        fs::write(&state, b"{broken").unwrap();
        let restored = store_read(&state, &json!({}), validate_state, Value::clone, true, &mut warnings).unwrap();
        assert_eq!(restored["1:2"]["armed"], true);
        assert!(warnings.iter().any(|w| w.contains("Saved timers recovered from the last valid state.")));
        let backups = fs::read_dir(dir.path()).unwrap().filter(|entry| {
            entry.as_ref().unwrap().file_name().to_string_lossy().contains(".invalid-")
        }).count();
        assert_eq!(backups, 1);
        assert_eq!(fs::read(&state).unwrap(), fs::read(format!("{}.last-good", state.display())).unwrap());
        assert!(validate_state(json!({"x":{"knownCooldowns":[0]}})).is_err());
    }
    #[test]
    fn dungeon_table_is_compiled() {
        assert!(dungeon_zones().contains(&3023) && dungeon_zones().contains(&9994));
        assert!(!dungeon_zones().contains(&13));
    }
}
