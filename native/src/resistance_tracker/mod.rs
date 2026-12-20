//! Native port of Boss True Resistance (`resistance-tracker` v1.0.0).
mod math;
mod protocol;
#[cfg(test)]
mod tests;

use self::math::AbnMeta;
use self::protocol::ProtocolInfo;
use crate::{
    chat::Chat,
    client_data::ClientData,
    game_model::Model,
    packet,
    ports::{Millis, Port, Services},
    query::{Request, Ticket, WakeRegistration},
    runtime::{Owner, Runtime},
    session::ClientServices,
    settings::Settings,
    transport::WakeSlot,
};
use anyhow::Result;
use indexmap::IndexMap;
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, HashMap},
    sync::{Arc, Mutex},
};
use toolbox_core::{CowHookOutcome, Dispatch, FieldValue, HookFilter, HookOptions};

const NICE_NAME: &str = "BTR";
const LOG_PREFIX: &str = "[Boss True Resistance]";

pub(crate) fn defaults() -> Value {
    json!({
        "enabled": true,
        "mode": "accurate",
        "minThrottle": 20000,
        "debug": false,
        "customOpcodes": {},
        "overrides": {},
    })
}

pub(crate) fn migrate_settings(data: Value) -> Value {
    let mut result = defaults();
    if let Value::Object(source) = data {
        if let Some(target) = result.as_object_mut() {
            for (key, value) in source {
                target.insert(key, value);
            }
        }
    }

    if !result["enabled"].is_boolean() {
        result["enabled"] = json!(true);
    }
    if !matches!(result["mode"].as_str(), Some("accurate" | "prediction")) {
        result["mode"] = json!("accurate");
    }

    let throttle = crate::js_number::number(&result["minThrottle"]);
    result["minThrottle"] = if throttle.is_finite() && throttle >= 500.0 {
        let rounded = math::js_round_f64(throttle);
        if rounded <= u64::MAX as f64 {
            json!(rounded as u64)
        } else {
            json!(rounded)
        }
    } else {
        json!(20000)
    };

    if !result["debug"].is_boolean() {
        result["debug"] = json!(false);
    }
    if !result["customOpcodes"].is_object() {
        result["customOpcodes"] = json!({});
    }
    if !result["overrides"].is_object() {
        result["overrides"] = json!({});
    }

    result
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    Accurate,
    Prediction,
}

impl Mode {
    fn as_str(self) -> &'static str {
        match self {
            Self::Accurate => "accurate",
            Self::Prediction => "prediction",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct OverrideEntry {
    physical: f64,
    magical: f64,
}

#[derive(Debug, Clone, PartialEq)]
struct Config {
    enabled: bool,
    mode: Mode,
    min_throttle: u64,
    debug: bool,
    overrides: BTreeMap<String, OverrideEntry>,
}

impl Config {
    fn read(raw: &Value) -> Self {
        let normalized = migrate_settings(raw.clone());
        let enabled = normalized["enabled"].as_bool().unwrap_or(true);
        let mode = if normalized["mode"].as_str() == Some("prediction") {
            Mode::Prediction
        } else {
            Mode::Accurate
        };
        let min_throttle = normalized["minThrottle"].as_u64().unwrap_or(20000).max(500);
        let debug = normalized["debug"].as_bool().unwrap_or(false);
        let mut overrides = BTreeMap::new();
        if let Some(map) = normalized["overrides"].as_object() {
            for (zone_key, entry) in map {
                if crate::settings::truthy(entry) {
                    overrides.insert(
                        zone_key.clone(),
                        OverrideEntry {
                            physical: math::to_finite(entry.get("physical"), 0.0),
                            magical: math::to_finite(entry.get("magical"), 0.0),
                        },
                    );
                }
            }
        }
        Self {
            enabled,
            mode,
            min_throttle,
            debug,
            overrides,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BaseSource {
    None,
    Override,
    Cached,
    Clean,
    Accurate,
    AccuratePending,
    Prediction,
}

impl BaseSource {
    fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Override => "override",
            Self::Cached => "cached",
            Self::Clean => "clean",
            Self::Accurate => "accurate",
            Self::AccuratePending => "accurate-pending",
            Self::Prediction => "prediction",
        }
    }

    fn parse(value: &str) -> Self {
        match value {
            "override" => Self::Override,
            "cached" => Self::Cached,
            "clean" => Self::Clean,
            "accurate" => Self::Accurate,
            "accurate-pending" => Self::AccuratePending,
            "prediction" => Self::Prediction,
            _ => Self::None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct BasePair {
    phys: f64,
    mag: f64,
}

#[derive(Debug, Clone)]
struct BossRecord {
    game_id: u64,
    zone_key: Option<String>,
    raw_phys: i32,
    raw_mag: i32,
    disp_phys: i32,
    disp_mag: i32,
    has_raw: bool,
    base_phys: f64,
    base_mag: f64,
    base_locked: bool,
    base_source: BaseSource,
    predicted_phys: f64,
    predicted_mag: f64,
    has_predicted: bool,
    phys_drop: f64,
    mag_drop: f64,
    stats_rev: Option<u64>,
}

impl BossRecord {
    fn new(game_id: u64, zone_key: Option<String>) -> Self {
        Self {
            game_id,
            zone_key,
            raw_phys: 0,
            raw_mag: 0,
            disp_phys: 0,
            disp_mag: 0,
            has_raw: false,
            base_phys: 0.0,
            base_mag: 0.0,
            base_locked: false,
            base_source: BaseSource::None,
            predicted_phys: 0.0,
            predicted_mag: 0.0,
            has_predicted: false,
            phys_drop: 0.0,
            mag_drop: 0.0,
            stats_rev: None,
        }
    }
}

#[derive(Debug, Clone)]
struct TargetAbnEntry {
    id: u32,
    stacks: f64,
    dyn_phys: i32,
    dyn_mag: i32,
    has_tooltip: bool,
    from_packet: bool,
}

#[derive(Debug, Clone)]
struct TargetAbnormals {
    entries: IndexMap<u32, TargetAbnEntry>,
    dirty: bool,
    static_phys: f64,
    static_mag: f64,
    dyn_phys: f64,
    dyn_mag: f64,
    phys_mult: f64,
    mag_mult: f64,
    has_dynamic: bool,
    has_pending_dc: bool,
    unresolved_count: usize,
}

impl TargetAbnormals {
    fn new(entries: IndexMap<u32, TargetAbnEntry>) -> Self {
        Self {
            entries,
            dirty: true,
            static_phys: 0.0,
            static_mag: 0.0,
            dyn_phys: 0.0,
            dyn_mag: 0.0,
            phys_mult: 1.0,
            mag_mult: 1.0,
            has_dynamic: false,
            has_pending_dc: false,
            unresolved_count: 0,
        }
    }
}

enum OutgoingPacket {
    TooltipRequest { game_id: u64, abn_id: u32 },
    NpcResistance { game_id: u64, phys: i32, mag: i32 },
}

fn flush_packets(dispatch: &mut Dispatch, packets: Vec<OutgoingPacket>) -> Result<()> {
    for pkt in packets {
        match pkt {
            OutgoingPacket::TooltipRequest { game_id, abn_id } => {
                let _ = packet::send(
                    dispatch,
                    "C_REQUEST_ABNORMALITY_TOOLTIP_VALUE",
                    1,
                    json!({ "gameId": game_id, "id": abn_id }),
                );
            }
            OutgoingPacket::NpcResistance { game_id, phys, mag } => {
                packet::send(
                    dispatch,
                    protocol::PACKET_NAME,
                    1,
                    json!({
                        "gameId": game_id,
                        "physicalResistance": phys,
                        "magicalResistance": mag,
                    }),
                )?;
            }
        }
    }
    Ok(())
}

struct Tracker {
    owner: Owner,
    settings: Arc<Settings>,
    last_settings_rev: u64,
    cfg: Config,
    chat: Arc<Chat>,
    clock: Millis,
    model: Option<Arc<Model>>,
    client_data: Option<Arc<ClientData>>,
    client_services: Option<ClientServices>,
    _wake_registration: Option<WakeRegistration>,
    wake: WakeSlot,
    protocol: ProtocolInfo,
    destroyed: bool,
    needs_refresh: bool,

    // Player effective stat snapshot
    my_game_id: Option<u64>,
    has_stats: bool,
    stats_rev: u64,
    phys_pierce: f64,
    mag_pierce: f64,
    phys_ignore: f64,
    mag_ignore: f64,
    phys_rate: f64,
    mag_rate: f64,

    // Boss & abnormality state
    active_boss: Option<u64>,
    bosses: IndexMap<u64, BossRecord>,
    session_base_cache: IndexMap<String, BasePair>,
    target_abnormals: IndexMap<u64, TargetAbnormals>,
    abn_meta_cache: HashMap<u32, Option<AbnMeta>>,
    dc_pending: HashMap<u32, Ticket>,
    tooltip_throttle: HashMap<(u64, u32), (u64, f64)>,
}

impl Tracker {
    fn current_my_game_id(&self) -> Option<u64> {
        self.my_game_id.or_else(|| {
            self.model
                .as_ref()
                .and_then(|m| m.me.snapshot()["gameId"].as_u64())
                .filter(|&id| id != 0)
        })
    }

    fn is_my_game_id(&self, id: u64) -> bool {
        id != 0
            && (self.my_game_id == Some(id)
                || self.model.as_ref().is_some_and(|m| m.me.is(id)))
    }

    fn is_dc_ready(&self) -> bool {
        self.client_data
            .as_ref()
            .is_some_and(|data| data.has_abnormalities())
    }

    fn sync_settings(&mut self) {
        let rev = self.settings.revision();
        if rev == self.last_settings_rev {
            return;
        }
        self.last_settings_rev = rev;
        let new_cfg = Config::read(&self.settings.data_shared());

        if new_cfg.overrides != self.cfg.overrides {
            for boss in self.bosses.values_mut() {
                if let Some(ov) = boss
                    .zone_key
                    .as_deref()
                    .and_then(|zk| new_cfg.overrides.get(zk))
                {
                    if boss.base_source != BaseSource::Override
                        || boss.base_phys != ov.physical
                        || boss.base_mag != ov.magical
                    {
                        boss.base_phys = ov.physical;
                        boss.base_mag = ov.magical;
                        boss.base_locked = true;
                        boss.base_source = BaseSource::Override;
                        boss.stats_rev = None;
                        if Some(boss.game_id) == self.active_boss {
                            self.needs_refresh = true;
                        }
                    }
                } else if boss.base_source == BaseSource::Override {
                    boss.base_phys = 0.0;
                    boss.base_mag = 0.0;
                    boss.base_locked = false;
                    boss.has_predicted = false;
                    boss.base_source = BaseSource::None;
                    boss.stats_rev = None;
                    if Some(boss.game_id) == self.active_boss {
                        self.needs_refresh = true;
                    }
                }
            }
        }

        if new_cfg.enabled != self.cfg.enabled || new_cfg.mode != self.cfg.mode {
            self.needs_refresh = true;
        }

        self.cfg = new_cfg;
    }

    fn create_boss_record(&mut self, game_id: u64, zone_key: Option<String>) {
        self.bosses.insert(game_id, BossRecord::new(game_id, zone_key));
        self.apply_override_if_present(game_id);
    }

    fn apply_override_if_present(&mut self, game_id: u64) -> bool {
        let Some(boss) = self.bosses.get_mut(&game_id) else {
            return false;
        };
        let Some(ov) = boss
            .zone_key
            .as_deref()
            .and_then(|zk| self.cfg.overrides.get(zk))
        else {
            return false;
        };
        boss.base_phys = ov.physical;
        boss.base_mag = ov.magical;
        boss.base_locked = true;
        boss.base_source = BaseSource::Override;
        boss.stats_rev = None;
        true
    }

    fn set_boss_base(
        &mut self,
        game_id: u64,
        phys: f64,
        mag: f64,
        source: BaseSource,
        lock: bool,
    ) {
        let Some(boss) = self.bosses.get_mut(&game_id) else {
            return;
        };
        if boss.base_phys != phys || boss.base_mag != mag {
            boss.base_phys = phys;
            boss.base_mag = mag;
            boss.stats_rev = None;
        }
        boss.base_source = source;
        if lock {
            boss.base_locked = true;
        }
    }

    fn clear_zone_state(&mut self) {
        self.active_boss = None;
        self.bosses.clear();
        self.target_abnormals.clear();
        self.tooltip_throttle.clear();
    }

    fn remove_entity(&mut self, game_id: u64) {
        if self.active_boss == Some(game_id) {
            self.active_boss = None;
        }
        self.bosses.shift_remove(&game_id);
        self.target_abnormals.shift_remove(&game_id);
    }

    /// Returns `None` when DC is not ready yet (and may spawn a lazy `dcquery`),
    /// `Some(None)` when confirmed non-resistance, or `Some(Some(meta))` when resistance-affecting.
    fn get_abnormality_meta(&mut self, id: u32, allow_lazy_query: bool) -> Option<Option<AbnMeta>> {
        if let Some(&cached) = self.abn_meta_cache.get(&id) {
            return Some(cached);
        }

        if let Some(data) = &self.client_data {
            if data.has_abnormalities() {
                let effects_val = data
                    .get("abnormalities", u64::from(id))
                    .and_then(|attrs| attrs.lock().unwrap().get("effects").cloned());
                let parsed = math::parse_abnormality_effects_slice(
                    id,
                    effects_val.as_ref().and_then(Value::as_array).map(Vec::as_slice),
                );
                self.abn_meta_cache.insert(id, parsed);
                return Some(parsed);
            }
        }

        if allow_lazy_query && !self.dc_pending.contains_key(&id) {
            if let Some(client) = &self.client_services {
                let request = Request {
                    query: "/Abnormality/Abnormal@id=?".into(),
                    arguments: json!([id]),
                    find_all: true,
                    children: true,
                    attribute_filter: json!(["id", "method", "tickInterval", "type", "value"]),
                };
                if let Ok(ticket) =
                    client
                        .queries
                        .request(client.client_id, &self.owner, request, 30_000)
                {
                    self.dc_pending.insert(id, ticket);
                }
            }
        }

        None
    }

    fn get_target_summary(&mut self, game_id: u64) -> Option<&TargetAbnormals> {
        if !self.target_abnormals.get(&game_id)?.dirty {
            return self.target_abnormals.get(&game_id);
        }

        let mut target = self.target_abnormals.shift_remove(&game_id)?;
        let ids: Vec<u32> = target.entries.keys().copied().collect();

        let mut static_phys = 0.0;
        let mut static_mag = 0.0;
        let mut dyn_phys = 0.0;
        let mut dyn_mag = 0.0;
        let mut phys_mult = 1.0;
        let mut mag_mult = 1.0;
        let mut has_dynamic = false;
        let mut has_pending_dc = false;
        let mut unresolved_count = 0usize;

        for id in ids {
            let meta = self.get_abnormality_meta(id, true);
            let Some(entry) = target.entries.get(&id).cloned() else {
                continue;
            };

            match meta {
                None => {
                    has_pending_dc = true;
                    if entry.has_tooltip {
                        has_dynamic = true;
                        dyn_phys += f64::from(entry.dyn_phys);
                        dyn_mag += f64::from(entry.dyn_mag);
                    }
                }
                Some(None) => {
                    if entry.has_tooltip {
                        has_dynamic = true;
                        dyn_phys += f64::from(entry.dyn_phys);
                        dyn_mag += f64::from(entry.dyn_mag);
                    } else {
                        target.entries.shift_remove(&id);
                    }
                }
                Some(Some(meta)) => {
                    if meta.dynamic || entry.has_tooltip {
                        has_dynamic = true;
                        if entry.has_tooltip {
                            dyn_phys += f64::from(entry.dyn_phys);
                            dyn_mag += f64::from(entry.dyn_mag);
                        } else {
                            unresolved_count += 1;
                        }
                    } else {
                        let mult = if meta.stackable { entry.stacks } else { 1.0 };
                        static_phys += (meta.phys_flat * mult).trunc();
                        static_mag += (meta.mag_flat * mult).trunc();
                        phys_mult *= meta.phys_mult;
                        mag_mult *= meta.mag_mult;
                    }
                }
            }
        }

        if target.entries.is_empty() {
            return None;
        }

        target.static_phys = static_phys;
        target.static_mag = static_mag;
        target.dyn_phys = dyn_phys;
        target.dyn_mag = dyn_mag;
        target.phys_mult = if phys_mult > 0.0 { phys_mult } else { 1.0 };
        target.mag_mult = if mag_mult > 0.0 { mag_mult } else { 1.0 };
        target.has_dynamic = has_dynamic;
        target.has_pending_dc = has_pending_dc;
        target.unresolved_count = unresolved_count;
        target.dirty = has_pending_dc;
        self.target_abnormals.insert(game_id, target);
        self.target_abnormals.get(&game_id)
    }

    fn inspect_boss_abnormals(&mut self, game_id: u64, out: &mut Vec<OutgoingPacket>) {
        if self.bosses.get(&game_id).is_none_or(|b| b.base_locked) {
            return;
        }
        let Some(entries) = self.target_abnormals.get(&game_id).map(|t| {
            t.entries
                .iter()
                .map(|(&id, e)| (id, e.has_tooltip))
                .collect::<Vec<_>>()
        }) else {
            return;
        };

        for (id, has_tooltip) in entries {
            let meta = self.get_abnormality_meta(id, true);
            if meta.flatten().is_some_and(|m| m.dynamic) && !has_tooltip {
                self.maybe_request_tooltip(game_id, id, true, out);
            }
        }
    }

    fn maybe_request_tooltip(
        &mut self,
        game_id: u64,
        abn_id: u32,
        force_if_unseen: bool,
        out: &mut Vec<OutgoingPacket>,
    ) {
        if !self.cfg.enabled
            || self.cfg.mode != Mode::Accurate
            || !self.protocol.can_request_tooltip
        {
            return;
        }

        let Some(boss) = self.bosses.get(&game_id) else {
            return;
        };
        if boss.base_locked {
            return;
        }
        if let Some(zk) = boss.zone_key.as_deref() {
            if self.cfg.overrides.contains_key(zk) || self.session_base_cache.contains_key(zk) {
                return;
            }
        }

        let key = (game_id, abn_id);
        let now = (self.clock)();
        let last = self.tooltip_throttle.get(&key).copied();
        let entry_info = self
            .target_abnormals
            .get(&game_id)
            .and_then(|t| t.entries.get(&abn_id))
            .map(|e| (e.has_tooltip, e.stacks));
        let has_value = entry_info.is_some_and(|(has_tooltip, _)| has_tooltip);
        let stacks = entry_info.map_or(1.0, |(_, stacks)| stacks);

        let should_send = match last {
            None => true,
            Some((prev_at, prev_stacks)) => {
                (force_if_unseen && !has_value && prev_stacks != stacks)
                    || now.saturating_sub(prev_at) >= self.cfg.min_throttle
            }
        };

        if should_send {
            self.tooltip_throttle.insert(key, (now, stacks));
            if self.cfg.debug {
                self.chat.log(&format!(
                    "{LOG_PREFIX} [debug] Requesting tooltip boss={game_id} abn={abn_id}"
                ));
            }
            out.push(OutgoingPacket::TooltipRequest { game_id, abn_id });
        }
    }

    fn update_base(&mut self, game_id: u64, out: &mut Vec<OutgoingPacket>) {
        if self.apply_override_if_present(game_id) {
            return;
        }

        let zone_key = self.bosses.get(&game_id).and_then(|b| b.zone_key.clone());
        if let Some(zk) = zone_key.as_deref() {
            if let Some(cached) = self.session_base_cache.get(zk).copied() {
                self.set_boss_base(game_id, cached.phys, cached.mag, BaseSource::Cached, true);
                return;
            }
        }

        let dc_ready = self.is_dc_ready();
        let summary = self.get_target_summary(game_id).cloned();
        let Some((raw_phys, raw_mag, has_predicted, pred_phys, pred_mag)) = self
            .bosses
            .get(&game_id)
            .map(|b| {
                (
                    b.raw_phys,
                    b.raw_mag,
                    b.has_predicted,
                    b.predicted_phys,
                    b.predicted_mag,
                )
            })
        else {
            return;
        };

        if dc_ready
            && summary
                .as_ref()
                .is_none_or(|t| !t.has_dynamic && !t.has_pending_dc)
        {
            let (phys, mag) = match summary.as_ref() {
                Some(t) => (
                    f64::from(math::js_round(
                        (f64::from(raw_phys) - t.static_phys) / t.phys_mult,
                    )),
                    f64::from(math::js_round(
                        (f64::from(raw_mag) - t.static_mag) / t.mag_mult,
                    )),
                ),
                None => (f64::from(raw_phys), f64::from(raw_mag)),
            };
            self.set_boss_base(game_id, phys, mag, BaseSource::Clean, true);
            if let Some(zk) = zone_key {
                self.session_base_cache
                    .insert(zk, BasePair { phys, mag });
            }
            return;
        }

        let (est_phys, est_mag) = match summary.as_ref() {
            Some(t) => (
                f64::from(math::js_round(
                    (f64::from(raw_phys) - t.static_phys - t.dyn_phys) / t.phys_mult,
                )),
                f64::from(math::js_round(
                    (f64::from(raw_mag) - t.static_mag - t.dyn_mag) / t.mag_mult,
                )),
            ),
            None => (f64::from(raw_phys), f64::from(raw_mag)),
        };

        if self.cfg.mode == Mode::Accurate {
            let unresolved = summary.as_ref().map_or(0, |t| t.unresolved_count);
            if unresolved > 0 {
                let to_request: Vec<u32> = self
                    .target_abnormals
                    .get(&game_id)
                    .map(|t| {
                        t.entries
                            .iter()
                            .filter(|&(&id, entry)| {
                                !entry.has_tooltip
                                    && self
                                        .abn_meta_cache
                                        .get(&id)
                                        .copied()
                                        .flatten()
                                        .is_some_and(|m| m.dynamic)
                            })
                            .map(|(&id, _)| id)
                            .collect()
                    })
                    .unwrap_or_default();
                for abn_id in to_request {
                    self.maybe_request_tooltip(game_id, abn_id, true, out);
                }
            }
            let source = if unresolved > 0 {
                BaseSource::AccuratePending
            } else {
                BaseSource::Accurate
            };
            self.set_boss_base(game_id, est_phys, est_mag, source, false);
            return;
        }

        let (final_phys, final_mag) = if !has_predicted {
            if let Some(boss) = self.bosses.get_mut(&game_id) {
                boss.predicted_phys = est_phys;
                boss.predicted_mag = est_mag;
                boss.has_predicted = true;
            }
            (est_phys, est_mag)
        } else {
            (pred_phys, pred_mag)
        };
        self.set_boss_base(game_id, final_phys, final_mag, BaseSource::Prediction, false);
    }

    fn refresh_active_boss(&mut self, out: &mut Vec<OutgoingPacket>) {
        if !self.protocol.ready {
            return;
        }
        let Some(game_id) = self.active_boss else {
            return;
        };
        let Some((raw_phys, raw_mag, has_raw, base_locked, disp_phys, disp_mag)) =
            self.bosses.get(&game_id).map(|b| {
                (
                    b.raw_phys,
                    b.raw_mag,
                    b.has_raw,
                    b.base_locked,
                    b.disp_phys,
                    b.disp_mag,
                )
            })
        else {
            return;
        };
        if !has_raw {
            return;
        }

        let mut phys = raw_phys;
        let mut mag = raw_mag;

        if self.cfg.enabled && self.has_stats {
            if !base_locked {
                self.update_base(game_id, out);
            }
            let boss = self.bosses.get_mut(&game_id).unwrap();
            if boss.stats_rev != Some(self.stats_rev) {
                boss.phys_drop =
                    math::personal_drop(boss.base_phys, self.phys_rate, self.phys_ignore);
                boss.mag_drop = math::personal_drop(boss.base_mag, self.mag_rate, self.mag_ignore);
                boss.stats_rev = Some(self.stats_rev);
            }
            phys = math::effective_resistance(f64::from(raw_phys), boss.phys_drop);
            mag = math::effective_resistance(f64::from(raw_mag), boss.mag_drop);
        }

        if phys == disp_phys && mag == disp_mag {
            return;
        }

        if let Some(boss) = self.bosses.get_mut(&game_id) {
            boss.disp_phys = phys;
            boss.disp_mag = mag;
        }
        out.push(OutgoingPacket::NpcResistance { game_id, phys, mag });
    }

    fn format_tracked_abnormals(&mut self, game_id: u64) -> String {
        let Some(entries) = self
            .get_target_summary(game_id)
            .filter(|t| !t.entries.is_empty())
            .map(|t| t.entries.values().cloned().collect::<Vec<_>>())
        else {
            return "none".into();
        };

        let mut parts = Vec::new();
        for entry in entries {
            let meta = self.abn_meta_cache.get(&entry.id).copied().flatten();
            if entry.has_tooltip {
                parts.push(format!(
                    "{}(dyn:{}/{})",
                    entry.id, entry.dyn_phys, entry.dyn_mag
                ));
            } else if meta.is_some_and(|m| m.dynamic) {
                parts.push(format!("{}(dyn:pending)", entry.id));
            } else if let Some(meta) = meta {
                let mult = if meta.stackable { entry.stacks } else { 1.0 };
                let p = (meta.phys_flat * mult).trunc() as i64;
                let m = (meta.mag_flat * mult).trunc() as i64;
                let suffix = if entry.stacks > 1.0 {
                    format!("x{}", crate::js_number::display(entry.stacks))
                } else {
                    String::new()
                };
                parts.push(format!("{}(static:{p}/{m}{suffix})", entry.id));
            }
        }

        if parts.is_empty() {
            "none".into()
        } else {
            parts.join(", ")
        }
    }

    fn on_player_stat_update(&mut self, event: &BTreeMap<String, FieldValue>) -> Vec<OutgoingPacket> {
        let mut out = Vec::new();
        let phys_pierce = (math::field_to_finite(event.get("piercingPhysical"), 0.0)
            + math::field_to_finite(event.get("piercingPhysicalBonus"), 0.0))
        .max(0.0);
        let mag_pierce = (math::field_to_finite(event.get("piercingMagical"), 0.0)
            + math::field_to_finite(event.get("piercingMagicalBonus"), 0.0))
        .max(0.0);
        let phys_ignore = (math::field_to_finite(event.get("defenseReductionPhysical"), 0.0)
            + math::field_to_finite(event.get("defenseReductionPhysicalBonus"), 0.0))
        .max(0.0);
        let mag_ignore = (math::field_to_finite(event.get("defenseReductionMagical"), 0.0)
            + math::field_to_finite(event.get("defenseReductionMagicalBonus"), 0.0))
        .max(0.0);

        if self.has_stats
            && phys_pierce == self.phys_pierce
            && mag_pierce == self.mag_pierce
            && phys_ignore == self.phys_ignore
            && mag_ignore == self.mag_ignore
        {
            return out;
        }

        self.has_stats = true;
        self.phys_pierce = phys_pierce;
        self.mag_pierce = mag_pierce;
        self.phys_ignore = phys_ignore;
        self.mag_ignore = mag_ignore;
        self.phys_rate = math::pierce_rate(phys_pierce);
        self.mag_rate = math::pierce_rate(mag_pierce);
        self.stats_rev = self.stats_rev.wrapping_add(1);

        self.refresh_active_boss(&mut out);
        out
    }

    fn on_boss_gage_info(
        &mut self,
        game_id: u64,
        hunting_zone_id: u64,
        template_id: u64,
    ) -> Vec<OutgoingPacket> {
        let mut out = Vec::new();
        let zone_key = format!("{hunting_zone_id}:{template_id}");
        if !self.bosses.contains_key(&game_id) {
            self.create_boss_record(game_id, Some(zone_key));
            self.active_boss = Some(game_id);
            self.inspect_boss_abnormals(game_id, &mut out);
            return out;
        }

        self.active_boss = Some(game_id);
        let prev_zone = self.bosses.get(&game_id).and_then(|b| b.zone_key.clone());
        if prev_zone.as_deref() != Some(zone_key.as_str()) {
            if let Some(boss) = self.bosses.get_mut(&game_id) {
                boss.zone_key = Some(zone_key.clone());
            }
            if self.apply_override_if_present(game_id) {
                if self.bosses.get(&game_id).is_some_and(|b| b.has_raw) {
                    self.refresh_active_boss(&mut out);
                }
            } else if let Some((base_phys, base_mag, has_raw, locked_clean)) =
                self.bosses.get(&game_id).map(|b| {
                    (
                        b.base_phys,
                        b.base_mag,
                        b.has_raw,
                        b.base_locked && b.base_source == BaseSource::Clean,
                    )
                })
            {
                if locked_clean {
                    self.session_base_cache.insert(
                        zone_key,
                        BasePair {
                            phys: base_phys,
                            mag: base_mag,
                        },
                    );
                } else if has_raw {
                    self.refresh_active_boss(&mut out);
                }
            }
        }
        out
    }

    fn on_abnormality_begin(
        &mut self,
        target_id: u64,
        abn_id: u32,
        stacks_field: Option<&FieldValue>,
        values_field: Option<&FieldValue>,
    ) -> Vec<OutgoingPacket> {
        let mut out = Vec::new();
        if self.is_my_game_id(target_id) {
            return out;
        }

        let packet_values = math::extract_tooltip_values_field(values_field, Some(abn_id));
        let is_boss = self.bosses.contains_key(&target_id);
        let meta = self.get_abnormality_meta(abn_id, is_boss);

        // Fast-path discard: confirmed non-resistance abnormality with no inline resistance values
        if matches!(meta, Some(None)) && packet_values.is_none() {
            return out;
        }

        let stacks = math::field_to_finite(stacks_field, 1.0).max(1.0);
        let target = self
            .target_abnormals
            .entry(target_id)
            .or_insert_with(|| TargetAbnormals::new(IndexMap::new()));
        target.entries.insert(
            abn_id,
            TargetAbnEntry {
                id: abn_id,
                stacks,
                dyn_phys: packet_values.map_or(0, |v| v.phys),
                dyn_mag: packet_values.map_or(0, |v| v.mag),
                has_tooltip: packet_values.is_some(),
                from_packet: packet_values.is_some(),
            },
        );
        target.dirty = true;

        if is_boss
            && meta.flatten().is_some_and(|m| m.dynamic)
            && packet_values.is_none()
        {
            self.maybe_request_tooltip(target_id, abn_id, true, &mut out);
        }
        out
    }

    fn on_abnormality_refresh(
        &mut self,
        target_id: u64,
        abn_id: u32,
        stacks_field: Option<&FieldValue>,
    ) -> Vec<OutgoingPacket> {
        let mut out = Vec::new();
        if self.is_my_game_id(target_id) {
            return out;
        }

        let cached_meta = self.abn_meta_cache.get(&abn_id).copied();
        let has_existing = self
            .target_abnormals
            .get(&target_id)
            .is_some_and(|t| t.entries.contains_key(&abn_id));
        if matches!(cached_meta, Some(None)) && !has_existing {
            return out;
        }

        let is_boss = self.bosses.contains_key(&target_id);
        let meta = if let Some(cached) = cached_meta {
            Some(cached)
        } else {
            self.get_abnormality_meta(abn_id, is_boss)
        };
        if matches!(meta, Some(None)) && !has_existing {
            return out;
        }

        let stacks = math::field_to_finite(stacks_field, 1.0).max(1.0);
        let target = self
            .target_abnormals
            .entry(target_id)
            .or_insert_with(|| TargetAbnormals::new(IndexMap::new()));
        let (stacks_changed, from_packet) = if let Some(existing) = target.entries.get_mut(&abn_id) {
            let changed = existing.stacks != stacks;
            if changed {
                existing.stacks = stacks;
                target.dirty = true;
            }
            (changed, existing.from_packet)
        } else {
            target.entries.insert(
                abn_id,
                TargetAbnEntry {
                    id: abn_id,
                    stacks,
                    dyn_phys: 0,
                    dyn_mag: 0,
                    has_tooltip: false,
                    from_packet: false,
                },
            );
            target.dirty = true;
            (true, false)
        };

        if is_boss && (meta.flatten().is_some_and(|m| m.dynamic) || from_packet) {
            self.maybe_request_tooltip(target_id, abn_id, stacks_changed, &mut out);
        }
        out
    }

    fn on_abnormality_end(&mut self, target_id: u64, abn_id: u32) {
        let Some(target) = self.target_abnormals.get_mut(&target_id) else {
            return;
        };
        if target.entries.shift_remove(&abn_id).is_none() {
            return;
        }
        if target.entries.is_empty() {
            self.target_abnormals.shift_remove(&target_id);
        } else {
            target.dirty = true;
        }
    }

    fn on_abnormality_tooltip_value(
        &mut self,
        game_id: u64,
        abn_id: u32,
        values_field: Option<&FieldValue>,
    ) -> Vec<OutgoingPacket> {
        let mut out = Vec::new();
        let Some(parsed) = math::extract_tooltip_values_field(values_field, Some(abn_id)) else {
            return out;
        };

        let target = self
            .target_abnormals
            .entry(game_id)
            .or_insert_with(|| TargetAbnormals::new(IndexMap::new()));
        if let Some(existing) = target.entries.get_mut(&abn_id) {
            existing.dyn_phys = parsed.phys;
            existing.dyn_mag = parsed.mag;
            existing.has_tooltip = true;
        } else {
            target.entries.insert(
                abn_id,
                TargetAbnEntry {
                    id: abn_id,
                    stacks: 1.0,
                    dyn_phys: parsed.phys,
                    dyn_mag: parsed.mag,
                    has_tooltip: true,
                    from_packet: true,
                },
            );
        }
        target.dirty = true;

        if self.cfg.debug {
            self.chat.log(&format!(
                "{LOG_PREFIX} [debug] Tooltip boss={game_id} abn={abn_id} -> {}/{}",
                parsed.phys, parsed.mag
            ));
        }

        if self.active_boss == Some(game_id)
            && self.bosses.get(&game_id).is_some_and(|b| !b.base_locked)
        {
            self.refresh_active_boss(&mut out);
        }
        out
    }

    fn on_npc_resistance(
        &mut self,
        game_id: u64,
        raw_phys: i32,
        raw_mag: i32,
    ) -> (Option<(i32, i32)>, Vec<OutgoingPacket>) {
        let mut out = Vec::new();
        if !self.bosses.contains_key(&game_id) {
            self.create_boss_record(game_id, None);
        }

        self.active_boss = Some(game_id);
        {
            let boss = self.bosses.get_mut(&game_id).unwrap();
            boss.raw_phys = raw_phys;
            boss.raw_mag = raw_mag;
            boss.has_raw = true;
        }

        if !self.bosses.get(&game_id).unwrap().base_locked {
            self.update_base(game_id, &mut out);
        }

        if !self.cfg.enabled || !self.has_stats {
            let boss = self.bosses.get_mut(&game_id).unwrap();
            boss.disp_phys = raw_phys;
            boss.disp_mag = raw_mag;
            return (None, out);
        }

        let (
            phys_drop,
            mag_drop,
            base_phys,
            base_mag,
            base_source,
            zone_key,
            prev_disp_phys,
            prev_disp_mag,
        ) = {
            let boss = self.bosses.get_mut(&game_id).unwrap();
            if boss.stats_rev != Some(self.stats_rev) {
                boss.phys_drop =
                    math::personal_drop(boss.base_phys, self.phys_rate, self.phys_ignore);
                boss.mag_drop = math::personal_drop(boss.base_mag, self.mag_rate, self.mag_ignore);
                boss.stats_rev = Some(self.stats_rev);
            }
            (
                boss.phys_drop,
                boss.mag_drop,
                boss.base_phys,
                boss.base_mag,
                boss.base_source,
                boss.zone_key.clone(),
                boss.disp_phys,
                boss.disp_mag,
            )
        };

        let phys = math::effective_resistance(f64::from(raw_phys), phys_drop);
        let mag = math::effective_resistance(f64::from(raw_mag), mag_drop);

        if self.cfg.debug && (phys != prev_disp_phys || mag != prev_disp_mag) {
            self.chat.log(&format!(
                "{LOG_PREFIX} [debug] Boss {game_id} ({}) [{}]: server={raw_phys}/{raw_mag} base={}/{} -> true={phys}/{mag}",
                zone_key.as_deref().unwrap_or("unknown"),
                base_source.as_str(),
                crate::js_number::display(base_phys),
                crate::js_number::display(base_mag),
            ));
        }

        let boss = self.bosses.get_mut(&game_id).unwrap();
        boss.disp_phys = phys;
        boss.disp_mag = mag;
        (Some((phys, mag)), out)
    }

    fn poll(&mut self) -> Vec<OutgoingPacket> {
        let mut out = Vec::new();
        if self.destroyed {
            return out;
        }
        self.sync_settings();
        if !self.protocol.ready {
            return out;
        }

        if !self.dc_pending.is_empty() {
            let mut completed = Vec::new();
            let mut remaining = HashMap::new();
            for (id, ticket) in self.dc_pending.drain() {
                if let Some(result) = ticket.poll() {
                    completed.push((id, result));
                } else {
                    remaining.insert(id, ticket);
                }
            }
            self.dc_pending = remaining;

            for (id, result) in completed {
                let Ok(data) = result else {
                    continue;
                };
                let node = if let Some(arr) = data.as_array() {
                    arr.first()
                } else if data.is_object() {
                    Some(&data)
                } else {
                    None
                };
                let effects_opt: Option<Vec<Value>> = node.map(|node| {
                    node.get("children")
                        .and_then(Value::as_array)
                        .map(|children| {
                            children
                                .iter()
                                .map(|child| {
                                    child
                                        .get("attributes")
                                        .cloned()
                                        .unwrap_or_else(|| json!({}))
                                })
                                .collect()
                        })
                        .unwrap_or_default()
                });
                let parsed = math::parse_abnormality_effects_slice(id, effects_opt.as_deref());
                self.abn_meta_cache.insert(id, parsed);

                if let Some(active_id) = self.active_boss {
                    let has_abn = self.target_abnormals.get_mut(&active_id).is_some_and(|t| {
                        if t.entries.contains_key(&id) {
                            t.dirty = true;
                            true
                        } else {
                            false
                        }
                    });
                    if has_abn {
                        if parsed.is_some_and(|m| m.dynamic) {
                            self.maybe_request_tooltip(active_id, id, true, &mut out);
                        }
                        if self.bosses.get(&active_id).is_some_and(|b| !b.base_locked) {
                            self.refresh_active_boss(&mut out);
                        }
                    }
                }
            }
        }

        if self.needs_refresh {
            self.needs_refresh = false;
            self.refresh_active_boss(&mut out);
        }

        out
    }

    fn save_state(&self) -> Value {
        let bosses: Vec<Value> = self
            .bosses
            .iter()
            .map(|(&id, b)| {
                json!([
                    id,
                    {
                        "gameId": b.game_id,
                        "zoneKey": b.zone_key,
                        "rawPhys": b.raw_phys,
                        "rawMag": b.raw_mag,
                        "dispPhys": b.disp_phys,
                        "dispMag": b.disp_mag,
                        "hasRaw": b.has_raw,
                        "basePhys": b.base_phys,
                        "baseMag": b.base_mag,
                        "baseLocked": b.base_locked,
                        "baseSource": b.base_source.as_str(),
                        "predictedPhys": b.predicted_phys,
                        "predictedMag": b.predicted_mag,
                        "hasPredicted": b.has_predicted,
                        "physDrop": b.phys_drop,
                        "magDrop": b.mag_drop,
                        "statsRev": -1,
                    }
                ])
            })
            .collect();
        let session_cache: Vec<Value> = self
            .session_base_cache
            .iter()
            .map(|(k, v)| json!([k, { "phys": v.phys, "mag": v.mag }]))
            .collect();
        let target_abnormals: Vec<Value> = self
            .target_abnormals
            .iter()
            .map(|(&target, state)| {
                let entries: Vec<Value> = state
                    .entries
                    .iter()
                    .map(|(&id, e)| {
                        json!([
                            id,
                            {
                                "id": e.id,
                                "stacks": e.stacks,
                                "dynPhys": e.dyn_phys,
                                "dynMag": e.dyn_mag,
                                "hasTooltip": e.has_tooltip,
                                "fromPacket": e.from_packet,
                            }
                        ])
                    })
                    .collect();
                json!([target, entries])
            })
            .collect();

        json!({
            "hasStats": self.has_stats,
            "physPierce": self.phys_pierce,
            "magPierce": self.mag_pierce,
            "physIgnore": self.phys_ignore,
            "magIgnore": self.mag_ignore,
            "physRate": self.phys_rate,
            "magRate": self.mag_rate,
            "myGameId": self.current_my_game_id(),
            "activeBossId": self.active_boss,
            "bosses": bosses,
            "sessionBaseCache": session_cache,
            "targetAbnormals": target_abnormals,
        })
    }

    fn restore_state(&mut self, state: Value) {
        let Some(obj) = state.as_object() else {
            return;
        };

        self.has_stats = crate::settings::truthy(obj.get("hasStats").unwrap_or(&Value::Null));
        self.phys_pierce = math::to_finite(obj.get("physPierce"), 0.0);
        self.mag_pierce = math::to_finite(obj.get("magPierce"), 0.0);
        self.phys_ignore = math::to_finite(obj.get("physIgnore"), 0.0);
        self.mag_ignore = math::to_finite(obj.get("magIgnore"), 0.0);
        self.phys_rate = math::to_finite(obj.get("physRate"), 0.0);
        self.mag_rate = math::to_finite(obj.get("magRate"), 0.0);
        self.stats_rev = self.stats_rev.wrapping_add(1);

        if let Some(id) = obj.get("myGameId").and_then(json_u64).filter(|&id| id != 0) {
            self.my_game_id = Some(id);
        }

        self.bosses.clear();
        if let Some(bosses) = obj.get("bosses").and_then(Value::as_array) {
            for pair in bosses {
                let Some(pair) = pair.as_array() else {
                    continue;
                };
                if pair.len() < 2 {
                    continue;
                }
                let Some(id) = json_u64(&pair[0]) else {
                    continue;
                };
                let b = &pair[1];
                let Some(b_obj) = b.as_object() else {
                    continue;
                };
                self.bosses.insert(
                    id,
                    BossRecord {
                        game_id: b_obj.get("gameId").and_then(json_u64).unwrap_or(id),
                        zone_key: b_obj
                            .get("zoneKey")
                            .and_then(Value::as_str)
                            .map(str::to_owned),
                        raw_phys: math::to_finite(b_obj.get("rawPhys"), 0.0) as i32,
                        raw_mag: math::to_finite(b_obj.get("rawMag"), 0.0) as i32,
                        disp_phys: math::to_finite(b_obj.get("dispPhys"), 0.0) as i32,
                        disp_mag: math::to_finite(b_obj.get("dispMag"), 0.0) as i32,
                        has_raw: b_obj
                            .get("hasRaw")
                            .and_then(Value::as_bool)
                            .unwrap_or(false),
                        base_phys: math::to_finite(b_obj.get("basePhys"), 0.0),
                        base_mag: math::to_finite(b_obj.get("baseMag"), 0.0),
                        base_locked: b_obj
                            .get("baseLocked")
                            .and_then(Value::as_bool)
                            .unwrap_or(false),
                        base_source: b_obj
                            .get("baseSource")
                            .and_then(Value::as_str)
                            .map(BaseSource::parse)
                            .unwrap_or(BaseSource::None),
                        predicted_phys: math::to_finite(b_obj.get("predictedPhys"), 0.0),
                        predicted_mag: math::to_finite(b_obj.get("predictedMag"), 0.0),
                        has_predicted: b_obj
                            .get("hasPredicted")
                            .and_then(Value::as_bool)
                            .unwrap_or(false),
                        phys_drop: math::to_finite(b_obj.get("physDrop"), 0.0),
                        mag_drop: math::to_finite(b_obj.get("magDrop"), 0.0),
                        stats_rev: None,
                    },
                );
            }
        }

        self.session_base_cache.clear();
        if let Some(cache) = obj.get("sessionBaseCache").and_then(Value::as_array) {
            for pair in cache {
                let Some(pair) = pair.as_array() else {
                    continue;
                };
                if pair.len() < 2 {
                    continue;
                }
                let Some(key) = pair[0].as_str() else {
                    continue;
                };
                self.session_base_cache.insert(
                    key.to_owned(),
                    BasePair {
                        phys: math::to_finite(pair[1].get("phys"), 0.0),
                        mag: math::to_finite(pair[1].get("mag"), 0.0),
                    },
                );
            }
        }

        self.target_abnormals.clear();
        if let Some(targets) = obj.get("targetAbnormals").and_then(Value::as_array) {
            for pair in targets {
                let Some(pair) = pair.as_array() else {
                    continue;
                };
                if pair.len() < 2 {
                    continue;
                }
                let Some(target_id) = json_u64(&pair[0]) else {
                    continue;
                };
                let Some(raw_entries) = pair[1].as_array() else {
                    continue;
                };
                let mut entries = IndexMap::new();
                for entry_pair in raw_entries {
                    let Some(entry_pair) = entry_pair.as_array() else {
                        continue;
                    };
                    if entry_pair.len() < 2 {
                        continue;
                    }
                    let Some(abn_id) = json_u64(&entry_pair[0]).and_then(|v| u32::try_from(v).ok())
                    else {
                        continue;
                    };
                    let e = &entry_pair[1];
                    entries.insert(
                        abn_id,
                        TargetAbnEntry {
                            id: e
                                .get("id")
                                .and_then(json_u64)
                                .and_then(|v| u32::try_from(v).ok())
                                .unwrap_or(abn_id),
                            stacks: math::to_finite(e.get("stacks"), 1.0).max(1.0),
                            dyn_phys: math::to_finite(e.get("dynPhys"), 0.0) as i32,
                            dyn_mag: math::to_finite(e.get("dynMag"), 0.0) as i32,
                            has_tooltip: e
                                .get("hasTooltip")
                                .and_then(Value::as_bool)
                                .unwrap_or(false),
                            from_packet: e
                                .get("fromPacket")
                                .and_then(Value::as_bool)
                                .unwrap_or(false),
                        },
                    );
                }
                if !entries.is_empty() {
                    self.target_abnormals
                        .insert(target_id, TargetAbnormals::new(entries));
                }
            }
        }

        self.active_boss = obj
            .get("activeBossId")
            .and_then(json_u64)
            .filter(|id| self.bosses.contains_key(id));

        self.needs_refresh = true;
        if let Some(wake) = self.wake.lock().unwrap().clone() {
            wake();
        }
    }

    fn handle_command(
        &mut self,
        protocol_version: u32,
        args: &[String],
    ) -> Result<(Vec<String>, Vec<OutgoingPacket>)> {
        let mut messages = Vec::new();
        let mut packets = Vec::new();
        self.sync_settings();

        let Some(arg1) = args.first().map(String::as_str).filter(|s| !s.is_empty()) else {
            let enabled = self.settings.toggle("enabled", true)?;
            self.sync_settings();
            self.needs_refresh = false;
            self.refresh_active_boss(&mut packets);
            messages.push(format!(
                "Showing True Resistance: {}",
                if enabled { "ON" } else { "OFF" }
            ));
            return Ok((messages, packets));
        };

        match arg1.to_ascii_lowercase().as_str() {
            "on" => {
                self.settings.change("enabled", json!(true), true)?;
                self.sync_settings();
                self.needs_refresh = false;
                self.refresh_active_boss(&mut packets);
                messages.push("Showing True Resistance: ON".into());
            }
            "off" => {
                self.settings.change("enabled", json!(false), true)?;
                self.sync_settings();
                self.needs_refresh = false;
                self.refresh_active_boss(&mut packets);
                messages.push("Showing True Resistance: OFF (restored raw server values)".into());
            }
            "mode" => {
                let val = args
                    .get(1)
                    .map(|s| s.to_ascii_lowercase())
                    .unwrap_or_default();
                if val == "1" || val == "accurate" {
                    self.settings.change("mode", json!("accurate"), true)?;
                    self.sync_settings();
                    self.needs_refresh = false;
                    self.refresh_active_boss(&mut packets);
                    messages.push("Fallback mode set to: accurate".into());
                } else if val == "2" || val == "prediction" {
                    self.settings.change("mode", json!("prediction"), true)?;
                    self.sync_settings();
                    self.needs_refresh = false;
                    self.refresh_active_boss(&mut packets);
                    messages.push("Fallback mode set to: prediction (no C_ packets)".into());
                } else {
                    messages.push(format!(
                        "Current fallback mode: {}. Use: accurate (1) | prediction (2)",
                        self.cfg.mode.as_str()
                    ));
                }
            }
            "delay" => {
                let ms = args
                    .get(1)
                    .map(|s| crate::js_number::parse_int(s, Some(10)))
                    .unwrap_or(f64::NAN);
                if !ms.is_finite() || ms < 500.0 {
                    messages.push(format!(
                        "Current tooltip throttle delay: {} ms (minimum 500 ms).",
                        self.cfg.min_throttle
                    ));
                    return Ok((messages, packets));
                }
                let ms_u64 = if ms <= u64::MAX as f64 {
                    ms as u64
                } else {
                    u64::MAX
                };
                self.settings.change("minThrottle", json!(ms_u64), true)?;
                self.sync_settings();
                messages.push(format!("Tooltip recheck delay set to: {ms_u64} ms"));
            }
            "debug" => {
                let debug = self.settings.toggle("debug", true)?;
                self.sync_settings();
                messages.push(format!(
                    "Debug logging: {}",
                    if debug { "ON" } else { "OFF" }
                ));
            }
            "reset" => {
                self.session_base_cache.clear();
                let ids: Vec<u64> = self.bosses.keys().copied().collect();
                for id in ids {
                    if let Some(boss) = self.bosses.get_mut(&id) {
                        boss.base_locked = false;
                        boss.has_predicted = false;
                        boss.stats_rev = None;
                        boss.base_source = BaseSource::None;
                    }
                    self.apply_override_if_present(id);
                }
                self.refresh_active_boss(&mut packets);
                messages.push("Cleared cached boss base resistances.".into());
            }
            "setbase" => {
                let zone_key = self
                    .active_boss
                    .and_then(|id| self.bosses.get(&id))
                    .and_then(|b| b.zone_key.clone());
                let Some(zone_key) = zone_key else {
                    messages.push("No active boss to set base resistance for.".into());
                    return Ok((messages, packets));
                };
                let phys = args
                    .get(1)
                    .map(|s| crate::js_number::parse_int(s, Some(10)))
                    .unwrap_or(f64::NAN);
                let mag = match args.get(2) {
                    Some(arg3) => crate::js_number::parse_int(arg3, Some(10)),
                    None => phys,
                };
                if !phys.is_finite() || !mag.is_finite() {
                    messages.push("Usage: /8 resistances setbase <physical> [magical]".into());
                    return Ok((messages, packets));
                }
                let phys_val = json_int_or_f64(phys);
                let mag_val = json_int_or_f64(mag);
                self.settings.mutate(true, |data| {
                    if !data["overrides"].is_object() {
                        data["overrides"] = json!({});
                    }
                    data["overrides"][&zone_key] = json!({
                        "physical": phys_val,
                        "magical": mag_val,
                    });
                    Ok(())
                })?;
                self.sync_settings();
                self.needs_refresh = false;
                if let Some(active_id) = self.active_boss {
                    self.apply_override_if_present(active_id);
                }
                self.refresh_active_boss(&mut packets);
                messages.push(format!(
                    "Set base resistance override for {zone_key}: phys={}, mag={}",
                    crate::js_number::display(phys),
                    crate::js_number::display(mag),
                ));
            }
            "clearbase" => {
                let active_id = self.active_boss;
                let zone_key = active_id
                    .and_then(|id| self.bosses.get(&id))
                    .and_then(|b| b.zone_key.clone());
                let has_override = zone_key
                    .as_deref()
                    .is_some_and(|zk| self.cfg.overrides.contains_key(zk));
                if !has_override {
                    messages.push("No manual override set for the current boss.".into());
                    return Ok((messages, packets));
                }
                let zone_key = zone_key.unwrap();
                self.settings.mutate(true, |data| {
                    if let Some(overrides) = data["overrides"].as_object_mut() {
                        overrides.remove(&zone_key);
                    }
                    Ok(())
                })?;
                self.sync_settings();
                self.needs_refresh = false;
                if let Some(active_id) = active_id {
                    if let Some(boss) = self.bosses.get_mut(&active_id) {
                        boss.base_locked = false;
                        boss.has_predicted = false;
                        boss.stats_rev = None;
                        boss.base_source = BaseSource::None;
                    }
                }
                self.refresh_active_boss(&mut packets);
                messages.push(format!("Cleared base resistance override for {zone_key}."));
            }
            "status" | "info" => {
                messages.push(format!(
                    "Enabled: {} | Mode: {} | Protocol: {protocol_version} | DC loaded: {}",
                    self.cfg.enabled,
                    self.cfg.mode.as_str(),
                    self.is_dc_ready()
                ));
                messages.push(format!(
                    "Player stats -> Phys: pierce={:.1} ({:.2}%), ignore={} | Mag: pierce={:.1} ({:.2}%), ignore={}",
                    self.phys_pierce,
                    self.phys_rate * 100.0,
                    crate::js_number::display(self.phys_ignore),
                    self.mag_pierce,
                    self.mag_rate * 100.0,
                    crate::js_number::display(self.mag_ignore),
                ));
                let active = self.active_boss.and_then(|id| {
                    self.bosses.get(&id).filter(|b| b.has_raw).map(|b| {
                        (
                            id,
                            b.zone_key.clone(),
                            b.base_source,
                            b.base_phys,
                            b.base_mag,
                            b.raw_phys,
                            b.raw_mag,
                            b.disp_phys,
                            b.disp_mag,
                        )
                    })
                });
                if let Some((
                    boss_id,
                    zone_key,
                    base_source,
                    base_phys,
                    base_mag,
                    raw_phys,
                    raw_mag,
                    disp_phys,
                    disp_mag,
                )) = active
                {
                    messages.push(format!(
                        "Boss {} [{}] -> Base: {}/{} | Server: {}/{} | Displayed: {}/{}",
                        zone_key.as_deref().unwrap_or("unknown"),
                        base_source.as_str(),
                        crate::js_number::display(base_phys),
                        crate::js_number::display(base_mag),
                        raw_phys,
                        raw_mag,
                        disp_phys,
                        disp_mag,
                    ));
                    let tracked = self.format_tracked_abnormals(boss_id);
                    messages.push(format!("Tracked resistance abnorms: {tracked}"));
                } else {
                    messages.push("No active boss tracked yet.".into());
                }
            }
            _ => {
                messages.push("Usage: /8 resistances [on|off|status|mode accurate|prediction|delay <ms>|setbase <phys> [mag]|clearbase|reset|debug]".into());
            }
        }

        Ok((messages, packets))
    }

    fn cleanup(&mut self) {
        self.destroyed = true;
        self.active_boss = None;
        self.bosses.clear();
        self.target_abnormals.clear();
        self.tooltip_throttle.clear();
        self.dc_pending.clear();
        self._wake_registration.take();
    }
}

fn json_u64(value: &Value) -> Option<u64> {
    value
        .as_u64()
        .or_else(|| value.as_i64().and_then(|n| u64::try_from(n).ok()))
        .or_else(|| value.as_str().and_then(|s| s.parse::<u64>().ok()))
}

fn json_int_or_f64(value: f64) -> Value {
    if value.is_finite() && value.abs() <= i64::MAX as f64 {
        json!(value as i64)
    } else {
        json!(value)
    }
}

fn field_i32(field: Option<&FieldValue>) -> Option<i32> {
    match field {
        Some(FieldValue::Int32(v)) => Some(*v),
        Some(FieldValue::UInt32(v)) => Some(*v as i32),
        Some(FieldValue::Int16(v)) => Some(i32::from(*v)),
        Some(FieldValue::UInt16(v)) => Some(i32::from(*v)),
        Some(FieldValue::Byte(v)) => Some(i32::from(*v)),
        _ => None,
    }
}

fn field_bool(field: Option<&FieldValue>) -> bool {
    match field {
        Some(FieldValue::Bool(v)) => *v,
        Some(other) => crate::settings::truthy(&crate::game_model::value(other)),
        None => false,
    }
}

fn try_hook_parsed<F>(
    runtime: &mut Runtime,
    owner: &Owner,
    dispatch: &mut Dispatch,
    name: &str,
    options: HookOptions,
    callback: F,
) where
    F: Fn(
            &mut Dispatch,
            &BTreeMap<String, FieldValue>,
            bool,
            &toolbox_core::EventMetadata,
        ) -> Option<bool>
        + Send
        + Sync
        + 'static,
{
    if dispatch.opcode_for_name(name).is_none() {
        return;
    }
    if let Ok((version, _)) = dispatch.get_compiled_definition(name, None) {
        let _ = runtime.hook_parsed_readonly(owner, dispatch, name, version, options, callback);
    }
}

pub(crate) fn install(
    runtime: &mut Runtime,
    owner: &Owner,
    dispatch: &mut Dispatch,
    chat: Arc<Chat>,
    clock: Millis,
    services: &Services,
) -> Result<Port> {
    let settings = services.settings.get("resistance-tracker")?;
    let initial_data = settings.data_shared();
    let last_settings_rev = settings.revision();
    let cfg = Config::read(&initial_data);

    let wake_registration = services
        .client
        .as_ref()
        .and_then(|client| client.queries.bind_waker(owner, services.wake.clone()).ok());

    let client_data = services
        .client
        .as_ref()
        .and_then(|client| client.data.clone());

    let state = Arc::new(Mutex::new(Tracker {
        owner: owner.clone(),
        settings: settings.clone(),
        last_settings_rev,
        cfg,
        chat: chat.clone(),
        clock,
        model: services.model.clone(),
        client_data,
        client_services: services.client.clone(),
        _wake_registration: wake_registration,
        wake: services.wake.clone(),
        protocol: ProtocolInfo {
            ready: false,
            opcode: None,
            can_request_tooltip: false,
        },
        destroyed: false,
        needs_refresh: false,
        my_game_id: None,
        has_stats: false,
        stats_rev: 0,
        phys_pierce: 0.0,
        mag_pierce: 0.0,
        phys_ignore: 0.0,
        mag_ignore: 0.0,
        phys_rate: 0.0,
        mag_rate: 0.0,
        active_boss: None,
        bosses: IndexMap::new(),
        session_base_cache: IndexMap::new(),
        target_abnormals: IndexMap::new(),
        abn_meta_cache: HashMap::new(),
        dc_pending: HashMap::new(),
        tooltip_throttle: HashMap::new(),
    }));

    // Register commands FIRST (even if protocol binding fails).
    {
        let cmd_state = state.clone();
        let cmd_chat = chat.clone();
        runtime.register_command(owner, &["resistances", "res"], move |_, dispatch, args| {
            let (messages, packets) = {
                let mut guard = cmd_state.lock().unwrap();
                guard.handle_command(dispatch.protocol_version, args)?
            };
            flush_packets(dispatch, packets)?;
            for msg in messages {
                cmd_chat.message(dispatch, Some(NICE_NAME), &msg)?;
            }
            Ok(Value::Null)
        })?;
    }

    let protocol = protocol::install_protocol(dispatch, &initial_data, &chat);
    state.lock().unwrap().protocol = protocol;

    let cleanup_state = state.clone();
    let poll_state = state.clone();
    let save_state_ref = state.clone();
    let restore_state_ref = state.clone();

    let port = Port {
        owner: owner.clone(),
        settings: Some(settings),
        save: true,
        cleanup: Some(Arc::new(move || {
            cleanup_state.lock().unwrap().cleanup();
        })),
        poll: Some(Arc::new(move |dispatch| {
            let packets = poll_state.lock().unwrap().poll();
            flush_packets(dispatch, packets)
        })),
        save_state: Some(Arc::new(move || save_state_ref.lock().unwrap().save_state())),
        restore_state: Some(Arc::new(move |value| {
            restore_state_ref.lock().unwrap().restore_state(value);
        })),
    };

    if !protocol.ready {
        return Ok(port);
    }

    chat.log(&format!(
        "{LOG_PREFIX} Ready on protocol {} ({}={}, tooltip={}).",
        dispatch.protocol_version,
        protocol::PACKET_NAME,
        protocol.opcode.unwrap_or(0),
        if protocol.can_request_tooltip {
            "on"
        } else {
            "off"
        }
    ));

    let observe_opts = HookOptions {
        order: 0.0,
        filter: HookFilter {
            fake: None,
            ..HookFilter::default()
        },
        once: false,
    };

    // Track local player's gameId even when tera-game-state is not wired.
    {
        let st = state.clone();
        try_hook_parsed(
            runtime,
            owner,
            dispatch,
            "S_LOGIN",
            observe_opts,
            move |_, event, _, _| {
                if let Some(id) = event.get("gameId").and_then(FieldValue::as_u64) {
                    if id != 0 {
                        st.lock().unwrap().my_game_id = Some(id);
                    }
                }
                None
            },
        );
    }

    {
        let st = state.clone();
        let (version, _) = dispatch.get_compiled_definition("S_PLAYER_STAT_UPDATE", None)?;
        runtime.hook_parsed_readonly(
            owner,
            dispatch,
            "S_PLAYER_STAT_UPDATE",
            version,
            observe_opts,
            move |dispatch, event, _, _| {
                let packets = st.lock().unwrap().on_player_stat_update(event);
                let _ = flush_packets(dispatch, packets);
                None
            },
        )?;
    }

    {
        let st = state.clone();
        runtime.hook_event(owner, dispatch, "S_LOAD_TOPO", observe_opts, move |_, _| {
            st.lock().unwrap().clear_zone_state();
            None
        })?;
    }

    if dispatch.opcode_for_name("S_RETURN_TO_LOBBY").is_some() {
        let st = state.clone();
        let _ = runtime.hook_event(
            owner,
            dispatch,
            "S_RETURN_TO_LOBBY",
            observe_opts,
            move |_, _| {
                let mut guard = st.lock().unwrap();
                guard.clear_zone_state();
                guard.has_stats = false;
                guard.my_game_id = None;
                None
            },
        );
    }

    {
        let st = state.clone();
        let (version, _) = dispatch.get_compiled_definition("S_BOSS_GAGE_INFO", None)?;
        runtime.hook_parsed_readonly(
            owner,
            dispatch,
            "S_BOSS_GAGE_INFO",
            version,
            observe_opts,
            move |dispatch, event, _, _| {
                let Some(game_id) = event.get("id").and_then(FieldValue::as_u64) else {
                    return None;
                };
                let hunting_zone_id = event
                    .get("huntingZoneId")
                    .and_then(FieldValue::as_u64)
                    .unwrap_or(0);
                let template_id = event
                    .get("templateId")
                    .and_then(FieldValue::as_u64)
                    .unwrap_or(0);
                let packets = st
                    .lock()
                    .unwrap()
                    .on_boss_gage_info(game_id, hunting_zone_id, template_id);
                let _ = flush_packets(dispatch, packets);
                None
            },
        )?;
    }

    {
        let st = state.clone();
        if dispatch.opcode_for_name("S_DESPAWN_NPC").is_some() {
            if let Ok((version, _)) = dispatch.get_compiled_definition("S_DESPAWN_NPC", None) {
                let f_gid = dispatch
                    .flat_layout("S_DESPAWN_NPC", Some(version))
                    .ok()
                    .flatten()
                    .and_then(|l| l.field("gameId"));
                let _ = runtime.hook_lazy_readonly(
                    owner,
                    dispatch,
                    "S_DESPAWN_NPC",
                    version,
                    observe_opts,
                    move |dispatch, view, _, _| {
                        let gid = match (f_gid, view.flat()) {
                            (Some(f), Some(r)) => r.read_u64(f),
                            _ => view
                                .parsed(dispatch)
                                .ok()
                                .and_then(|e| e.get("gameId").and_then(FieldValue::as_u64)),
                        };
                        if let Some(game_id) = gid {
                            st.lock().unwrap().remove_entity(game_id);
                        }
                        None
                    },
                );
            }
        }
    }

    {
        let st = state.clone();
        if dispatch.opcode_for_name("S_DESPAWN_USER").is_some() {
            if let Ok((version, _)) = dispatch.get_compiled_definition("S_DESPAWN_USER", None) {
                let f_gid = dispatch
                    .flat_layout("S_DESPAWN_USER", Some(version))
                    .ok()
                    .flatten()
                    .and_then(|l| l.field("gameId"));
                let _ = runtime.hook_lazy_readonly(
                    owner,
                    dispatch,
                    "S_DESPAWN_USER",
                    version,
                    observe_opts,
                    move |dispatch, view, _, _| {
                        let gid = match (f_gid, view.flat()) {
                            (Some(f), Some(r)) => r.read_u64(f),
                            _ => view
                                .parsed(dispatch)
                                .ok()
                                .and_then(|e| e.get("gameId").and_then(FieldValue::as_u64)),
                        };
                        if let Some(game_id) = gid {
                            st.lock().unwrap().target_abnormals.shift_remove(&game_id);
                        }
                        None
                    },
                );
            }
        }
    }

    {
        let st = state.clone();
        if dispatch.opcode_for_name("S_CREATURE_LIFE").is_some() {
            if let Ok((version, _)) = dispatch.get_compiled_definition("S_CREATURE_LIFE", None) {
                let fields = dispatch
                    .flat_layout("S_CREATURE_LIFE", Some(version))
                    .ok()
                    .flatten()
                    .and_then(|l| Some((l.field("alive")?, l.field("gameId")?)));
                let _ = runtime.hook_lazy_readonly(
                    owner,
                    dispatch,
                    "S_CREATURE_LIFE",
                    version,
                    observe_opts,
                    move |dispatch, view, _, _| {
                        let dead_gid = match (fields, view.flat()) {
                            (Some((f_alive, f_gid)), Some(r)) => {
                                if r.read_bool(f_alive).unwrap_or(false) {
                                    return None;
                                }
                                r.read_u64(f_gid)
                            }
                            _ => {
                                let Ok(event) = view.parsed(dispatch) else {
                                    return None;
                                };
                                if field_bool(event.get("alive")) {
                                    return None;
                                }
                                event.get("gameId").and_then(FieldValue::as_u64)
                            }
                        };
                        if let Some(game_id) = dead_gid {
                            let mut guard = st.lock().unwrap();
                            if guard.bosses.contains_key(&game_id) {
                                guard.remove_entity(game_id);
                            }
                        }
                        None
                    },
                );
            }
        }
    }

    {
        let st = state.clone();
        let (version, _) = dispatch.get_compiled_definition("S_ABNORMALITY_BEGIN", None)?;
        let has_values = dispatch
            .definition_source("S_ABNORMALITY_BEGIN", version)
            .is_ok_and(|src| src.contains("values"));
        let fields = if has_values {
            None
        } else {
            dispatch
                .flat_layout("S_ABNORMALITY_BEGIN", Some(version))
                .ok()
                .flatten()
                .and_then(|l| Some((l.field("target")?, l.field("id")?, l.field("stacks")?)))
        };
        runtime.hook_lazy_readonly(
            owner,
            dispatch,
            "S_ABNORMALITY_BEGIN",
            version,
            observe_opts,
            move |dispatch, view, _, _| {
                let packets = match (fields, view.flat()) {
                    (Some((f_target, f_id, f_stacks)), Some(r)) => {
                        let Some(target) = r.read_u64(f_target) else {
                            return None;
                        };
                        let Some(abn_id) = r.read_u32(f_id) else {
                            return None;
                        };
                        let stacks = r.read_field(f_stacks);
                        st.lock().unwrap().on_abnormality_begin(
                            target,
                            abn_id,
                            stacks.as_ref(),
                            None,
                        )
                    }
                    _ => {
                        let Ok(event) = view.parsed(dispatch) else {
                            return None;
                        };
                        let Some(target) = event.get("target").and_then(FieldValue::as_u64) else {
                            return None;
                        };
                        let Some(abn_id) = event
                            .get("id")
                            .and_then(FieldValue::as_u64)
                            .and_then(|v| u32::try_from(v).ok())
                        else {
                            return None;
                        };
                        st.lock().unwrap().on_abnormality_begin(
                            target,
                            abn_id,
                            event.get("stacks"),
                            event.get("values"),
                        )
                    }
                };
                let _ = flush_packets(dispatch, packets);
                None
            },
        )?;
    }

    {
        let st = state.clone();
        let (version, _) = dispatch.get_compiled_definition("S_ABNORMALITY_REFRESH", None)?;
        let fields = dispatch
            .flat_layout("S_ABNORMALITY_REFRESH", Some(version))
            .ok()
            .flatten()
            .and_then(|l| Some((l.field("target")?, l.field("id")?, l.field("stacks")?)));
        runtime.hook_lazy_readonly(
            owner,
            dispatch,
            "S_ABNORMALITY_REFRESH",
            version,
            observe_opts,
            move |dispatch, view, _, _| {
                let packets = match (fields, view.flat()) {
                    (Some((f_target, f_id, f_stacks)), Some(r)) => {
                        let Some(target) = r.read_u64(f_target) else {
                            return None;
                        };
                        let Some(abn_id) = r.read_u32(f_id) else {
                            return None;
                        };
                        let stacks = r.read_field(f_stacks);
                        st.lock().unwrap().on_abnormality_refresh(
                            target,
                            abn_id,
                            stacks.as_ref(),
                        )
                    }
                    _ => {
                        let Ok(event) = view.parsed(dispatch) else {
                            return None;
                        };
                        let Some(target) = event.get("target").and_then(FieldValue::as_u64) else {
                            return None;
                        };
                        let Some(abn_id) = event
                            .get("id")
                            .and_then(FieldValue::as_u64)
                            .and_then(|v| u32::try_from(v).ok())
                        else {
                            return None;
                        };
                        st.lock().unwrap().on_abnormality_refresh(
                            target,
                            abn_id,
                            event.get("stacks"),
                        )
                    }
                };
                let _ = flush_packets(dispatch, packets);
                None
            },
        )?;
    }

    {
        let st = state.clone();
        let (version, _) = dispatch.get_compiled_definition("S_ABNORMALITY_END", None)?;
        let fields = dispatch
            .flat_layout("S_ABNORMALITY_END", Some(version))
            .ok()
            .flatten()
            .and_then(|l| Some((l.field("target")?, l.field("id")?)));
        runtime.hook_lazy_readonly(
            owner,
            dispatch,
            "S_ABNORMALITY_END",
            version,
            observe_opts,
            move |dispatch, view, _, _| {
                let pair = match (fields, view.flat()) {
                    (Some((f_target, f_id)), Some(r)) => {
                        r.read_u64(f_target).zip(r.read_u32(f_id))
                    }
                    _ => view.parsed(dispatch).ok().and_then(|event| {
                        Some((
                            event.get("target").and_then(FieldValue::as_u64)?,
                            event
                                .get("id")
                                .and_then(FieldValue::as_u64)
                                .and_then(|v| u32::try_from(v).ok())?,
                        ))
                    }),
                };
                if let Some((target, abn_id)) = pair {
                    st.lock().unwrap().on_abnormality_end(target, abn_id);
                }
                None
            },
        )?;
    }

    if protocol.can_request_tooltip {
        let st = state.clone();
        try_hook_parsed(
            runtime,
            owner,
            dispatch,
            "S_ABNORMALITY_TOOLTIP_VALUE",
            observe_opts,
            move |dispatch, event, _, _| {
                let Some(game_id) = event.get("gameId").and_then(FieldValue::as_u64) else {
                    return None;
                };
                let Some(abn_id) = event
                    .get("id")
                    .and_then(FieldValue::as_u64)
                    .and_then(|v| u32::try_from(v).ok())
                else {
                    return None;
                };
                let packets = st.lock().unwrap().on_abnormality_tooltip_value(
                    game_id,
                    abn_id,
                    event.get("values"),
                );
                let _ = flush_packets(dispatch, packets);
                None
            },
        );
    }

    // Hot path: intercept only real server packets (`fake: Some(false)`) so synthetic refreshes pass straight through.
    {
        let st = state.clone();
        runtime.hook_parsed_cow(
            owner,
            dispatch,
            protocol::PACKET_NAME,
            1,
            HookOptions {
                order: 0.0,
                filter: HookFilter {
                    fake: Some(false),
                    ..HookFilter::default()
                },
                once: false,
            },
            move |dispatch, event, _, _| {
                let Some(game_id) = event.get("gameId").and_then(FieldValue::as_u64) else {
                    return CowHookOutcome::Pass;
                };
                let Some(raw_phys) = field_i32(event.get("physicalResistance")) else {
                    return CowHookOutcome::Pass;
                };
                let Some(raw_mag) = field_i32(event.get("magicalResistance")) else {
                    return CowHookOutcome::Pass;
                };

                let (modified, packets) = st
                    .lock()
                    .unwrap()
                    .on_npc_resistance(game_id, raw_phys, raw_mag);
                let _ = flush_packets(dispatch, packets);

                if let Some((phys, mag)) = modified {
                    let mut updated = event.clone();
                    updated.insert("physicalResistance".into(), FieldValue::Int32(phys));
                    updated.insert("magicalResistance".into(), FieldValue::Int32(mag));
                    CowHookOutcome::Modified(updated)
                } else {
                    CowHookOutcome::Pass
                }
            },
        )?;
    }

    Ok(port)
}
