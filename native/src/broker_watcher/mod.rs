//! Native Rust port of Broker Watcher (`broker-watcher` v1.0.0) for Asura protocol 376012.
//! Watches selected Trade Broker items, verifies Mythical equipment support passivities
//! and support rolls via background tooltips, and announces matching listings in Toolbox chat.

pub mod catalog;
mod capture;
pub mod store;
mod tooltip;
#[cfg(test)]
mod tests;

use self::{
    capture::{Capture, CAPTURE_DURATION_MS},
    catalog::preset_for_item,
    store::{
        parse_settings_value, validate_query_packet, validate_settings_doc, SavedQuery, SeenStore,
        SettingsDoc, WatchEntry,
    },
    tooltip::{
        as_i32, as_i64, as_u32, as_u64, build_request, decode_detail, matches_rules,
        tooltip_key_from_event, ListingRow, TooltipRequest,
    },
};
use crate::{
    chat::Chat,
    console::Level,
    game::State as GameLifecycleState,
    game_model::Model,
    ports::{Millis, Port, Services},
    runtime::{Owner, Runtime},
    settings::Settings,
};
use anyhow::{ensure, Result};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use indexmap::IndexMap;
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, HashSet, VecDeque},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex,
    },
};
use toolbox_core::{
    Dispatch, FieldValue, HookFilter, HookOptions, ParsedHookOutcome, RawHookOutcome,
};

const SEARCH: &str = "C_TRADE_BROKER_WAITING_ITEM_LIST_NEW";
const PAGE: &str = "C_TRADE_BROKER_WAITING_ITEM_LIST_PAGE";
const REQUEST_TIMEOUT_MS: u64 = 10_000;
const REQUEST_GAP_MS: u64 = 1_000;
const RETRY_MIN_DELAY_MS: u64 = 30_000;
const RETIRED_TOOLTIP_TTL_MS: u64 = 30_000;
const MAX_RETIRED_TOOLTIPS: usize = 1_000;
const MAX_PAGE_COUNT: i32 = 1_000;
const BROKER_CONTRACT_TYPE: i32 = 28;
const CAPTURE_PACKETS: [&str; 6] = [
    SEARCH,
    "C_SHOW_ITEM_TOOLTIP",
    "C_SHOW_ITEM_TOOLTIP_EX",
    "C_REQUEST_NONDB_MYTHICITEM_TOOLTIP",
    "S_SHOW_ITEM_TOOLTIP",
    "S_TRADE_BROKER_WAITING_ITEM_LIST",
];
const BUSY_RAW_PACKETS: [&str; 5] = [
    PAGE,
    "C_TRADE_BROKER_WAITING_ITEM_LIST_SORT",
    "C_TRADE_BROKER_REGISTERED_ITEM_LIST",
    "C_TRADE_BROKER_BOUGHT_ITEM_LIST",
    "C_TRADE_BROKER_SOLD_ITEM_LIST",
];
const CONTRACT_CLOSE_PACKETS: [&str; 4] = [
    "S_CANCEL_CONTRACT",
    "S_REJECT_CONTRACT",
    "C_CANCEL_CONTRACT",
    "C_REJECT_CONTRACT",
];

pub(crate) fn defaults() -> Value {
    store::defaults_value()
}

pub(crate) fn validate_settings_value(value: &Value) -> Result<()> {
    let _ = parse_settings_value(value)?;
    Ok(())
}

pub fn html_escape(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for ch in value.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(ch),
        }
    }
    out
}

pub fn format_gold(copper: i128) -> String {
    let whole = copper / 10_000;
    let rem = (copper % 10_000).unsigned_abs();
    if rem == 0 {
        format!("{whole}g")
    } else {
        let padded = format!("{rem:04}");
        let trimmed = padded.trim_end_matches('0');
        format!("{whole}.{trimmed}g")
    }
}

fn format_server_id(value: &Value) -> String {
    match value {
        Value::Null => "undefined".into(),
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        Value::Bool(b) => b.to_string(),
        other => other.to_string(),
    }
}

fn resolve_scope(services: &Services, protocol_version: u32) -> (String, Value, String) {
    let server_val = services
        .client
        .as_ref()
        .map(|c| c.server_id.clone())
        .unwrap_or(Value::Null);
    let language = services
        .client
        .as_ref()
        .and_then(|c| {
            if !c.language.is_empty() {
                Some(c.language.clone())
            } else {
                c.external
                    .as_ref()
                    .map(|e| e.language.clone())
                    .filter(|s| !s.is_empty())
            }
        })
        .unwrap_or_default();
    let scope = format!(
        "{}/{}/{}/{}",
        services.publisher,
        format_server_id(&server_val),
        language,
        protocol_version
    );
    (scope, server_val, language)
}

#[derive(Clone)]
struct LearningCandidate {
    id: u32,
    packet: String,
    scope: String,
}

struct PendingListing {
    key: String,
    listing: ListingRow,
}

struct ActiveDetail {
    notification_key: String,
    listing: ListingRow,
    request: TooltipRequest,
    key: u64,
    sent: bool,
}

struct ActiveScan {
    id: u64,
    watch: WatchEntry,
    page: u32,
    page_count: Option<u32>,
    found: IndexMap<String, ListingRow>,
    pages: HashSet<u32>,
    awaiting: bool,
    pending: VecDeque<PendingListing>,
    detail: Option<ActiveDetail>,
}

struct RetiredTooltip {
    item: u32,
    until: u64,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum TimerSlot {
    Scan,
    Timeout,
    Capture,
}

#[derive(Clone, Copy)]
enum TimerAction {
    Scan,
    NextItem,
    SendDetail { scan_id: u64, detail_key: u64 },
    SendNextPage { scan_id: u64 },
    SearchTimeout { scan_id: u64 },
    DetailTimeout { scan_id: u64, detail_key: u64 },
    CaptureLimit,
}

enum OutgoingPacket {
    SearchRaw { scan_id: u64, bytes: Vec<u8> },
    PageRequest { scan_id: u64, page: u32 },
    TooltipRequest {
        scan_id: u64,
        detail_key: u64,
        request: TooltipRequest,
    },
}

#[derive(Default)]
struct Actions {
    cancel_timers: Vec<u64>,
    schedule_timers: Vec<(TimerSlot, u64, u64, TimerAction)>,
    packets: Vec<OutgoingPacket>,
    messages: Vec<String>,
    warnings: Vec<String>,
    flash: bool,
}

struct WatcherState {
    settings: Arc<Settings>,
    seen: SeenStore,
    model: Option<Arc<Model>>,
    clock: Millis,
    protocol_version: u32,
    publisher: String,
    server_id: Value,
    language: String,
    scope: String,
    player_name: Option<String>,

    ready: bool,
    busy: bool,
    capturing: bool,
    broker_contract: Option<i32>,

    current: Option<ActiveScan>,
    next_scan_id: u64,
    queue: VecDeque<u32>,
    learning: Option<u32>,
    candidate: Option<LearningCandidate>,
    start_after: Option<u32>,
    resume_not_before: u64,
    last_error: String,
    completed: u64,
    unverified: u64,
    checked: u64,
    detail_warned: bool,
    retired_tooltips: IndexMap<u64, RetiredTooltip>,

    scan_timer: Option<u64>,
    scan_token: u64,
    timeout_timer: Option<u64>,
    timeout_token: u64,
    capture_timer: Option<u64>,
    capture_token: u64,

    capture: Capture,
}

impl WatcherState {
    fn now(&self) -> u64 {
        (self.clock)()
    }

    fn doc(&self) -> Result<SettingsDoc> {
        parse_settings_value(&self.settings.data_shared())
    }

    fn state_snapshot_for_reload(&self) -> Value {
        json!({
            "player_name": self.player_name,
            "busy": self.busy,
            "broker_contract": self.broker_contract,
            "completed": self.completed,
            "last_error": self.last_error,
        })
    }

    fn restore_from_reload(&mut self, value: &Value) {
        if let Some(name) = value["player_name"].as_str() {
            self.player_name = Some(name.to_owned());
        }
        self.busy = value["busy"].as_bool().unwrap_or(false);
        self.broker_contract = value["broker_contract"].as_i64().map(|v| v as i32);
        self.completed = value["completed"].as_u64().unwrap_or(0);
        if let Some(err) = value["last_error"].as_str() {
            self.last_error = err.to_owned();
        }
    }

    fn self_name(&self) -> Option<String> {
        self.model
            .as_ref()
            .and_then(|m| {
                m.me.snapshot()
                    .get("name")
                    .and_then(Value::as_str)
                    .map(str::to_owned)
            })
            .filter(|name| !name.is_empty())
            .or_else(|| self.player_name.clone())
    }

    fn item_name(&self, id: u32) -> String {
        if let Some(model) = &self.model {
            if let Some(row) = model.me.data.get("items", u64::from(id)) {
                if let Some(name) = row
                    .lock()
                    .unwrap()
                    .get("name")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                {
                    return name.to_owned();
                }
            }
        }
        format!("Item {id}")
    }

    fn cancel_slot(&mut self, slot: TimerSlot, actions: &mut Actions) {
        let (timer, token) = match slot {
            TimerSlot::Scan => (&mut self.scan_timer, &mut self.scan_token),
            TimerSlot::Timeout => (&mut self.timeout_timer, &mut self.timeout_token),
            TimerSlot::Capture => (&mut self.capture_timer, &mut self.capture_token),
        };
        *token = token.wrapping_add(1);
        if let Some(id) = timer.take() {
            actions.cancel_timers.push(id);
        }
    }

    fn schedule_slot(
        &mut self,
        slot: TimerSlot,
        delay_ms: u64,
        action: TimerAction,
        actions: &mut Actions,
    ) {
        self.cancel_slot(slot, actions);
        let token = match slot {
            TimerSlot::Scan => self.scan_token,
            TimerSlot::Timeout => self.timeout_token,
            TimerSlot::Capture => self.capture_token,
        };
        actions
            .schedule_timers
            .push((slot, delay_ms, token, action));
    }

    fn bind_timer_id(&mut self, slot: TimerSlot, token: u64, id: u64) -> Option<u64> {
        let (timer, current_token) = match slot {
            TimerSlot::Scan => (&mut self.scan_timer, self.scan_token),
            TimerSlot::Timeout => (&mut self.timeout_timer, self.timeout_token),
            TimerSlot::Capture => (&mut self.capture_timer, self.capture_token),
        };
        if current_token == token {
            *timer = Some(id);
            None
        } else {
            Some(id)
        }
    }

    fn cancel(&mut self, actions: &mut Actions) {
        if let Some(current) = &self.current {
            if let Some(detail) = &current.detail {
                if detail.sent {
                    self.retire_tooltip(detail.key, detail.listing.item);
                }
            }
        }
        self.cancel_slot(TimerSlot::Scan, actions);
        self.cancel_slot(TimerSlot::Timeout, actions);
        self.current = None;
        self.queue.clear();
    }

    fn record_error(&mut self, msg: String, actions: &mut Actions) {
        self.last_error = msg.clone();
        actions.warnings.push(format!("Broker Watcher: {msg}"));
        actions
            .messages
            .push(format!("Scan interrupted. {}", html_escape(&msg)));
    }

    fn set_ready(&mut self, value: bool, actions: &mut Actions) {
        self.cancel(actions);
        self.ready = value;
        self.busy = false;
        self.broker_contract = None;
        self.learning = None;
        self.candidate = None;
        self.resume_not_before = 0;
        if self.ready {
            self.schedule_scan(REQUEST_GAP_MS, actions);
        }
    }

    fn set_busy(&mut self, value: bool, actions: &mut Actions) {
        self.cancel(actions);
        self.busy = value;
        if !self.busy {
            self.resume_not_before = self.now().saturating_add(REQUEST_TIMEOUT_MS);
            self.schedule_scan(REQUEST_GAP_MS, actions);
        }
    }

    fn schedule_scan(&mut self, delay_ms: u64, actions: &mut Actions) {
        self.cancel_slot(TimerSlot::Scan, actions);
        if !self.ready || self.busy || self.capturing || self.learning.is_some() {
            return;
        }
        let Ok(doc) = self.doc() else {
            return;
        };
        if !doc.enabled
            || !doc
                .watches
                .iter()
                .any(|w| w.query.as_ref().is_some_and(|q| q.scope == self.scope))
        {
            return;
        }
        let wait = self.resume_not_before.saturating_sub(self.now());
        let effective = delay_ms.max(wait);
        self.schedule_slot(TimerSlot::Scan, effective, TimerAction::Scan, actions);
    }

    fn scan(&mut self, actions: &mut Actions) {
        if !self.ready
            || self.busy
            || self.capturing
            || self.learning.is_some()
            || self.current.is_some()
        {
            return;
        }
        let Ok(doc) = self.doc() else {
            return;
        };
        if !doc.enabled {
            return;
        }
        let now = self.now();
        if now < self.resume_not_before {
            self.schedule_scan(REQUEST_GAP_MS, actions);
            return;
        }
        self.cancel_slot(TimerSlot::Scan, actions);
        self.seen.prune(now);
        self.unverified = 0;
        self.checked = 0;
        self.detail_warned = false;

        let mut ids: Vec<u32> = doc
            .watches
            .iter()
            .filter(|w| w.query.as_ref().is_some_and(|q| q.scope == self.scope))
            .map(|w| w.id)
            .collect();
        if let Some(after) = self.start_after.take() {
            if let Some(pos) = ids.iter().position(|&id| id == after) {
                ids.rotate_left(pos + 1);
            }
        }
        self.queue = VecDeque::from(ids);
        self.next_item(actions);
    }

    fn next_item(&mut self, actions: &mut Actions) {
        if !self.ready || self.busy || self.capturing || self.learning.is_some() {
            self.cancel(actions);
            return;
        }
        let Ok(doc) = self.doc() else {
            self.cancel(actions);
            return;
        };
        if !doc.enabled {
            self.cancel(actions);
            return;
        }
        let mut watch = None;
        while let Some(queued_id) = self.queue.pop_front() {
            if let Some(found) = doc.watches.iter().find(|w| {
                w.id == queued_id && w.query.as_ref().is_some_and(|q| q.scope == self.scope)
            }) {
                watch = Some(found.clone());
                break;
            }
        }
        let Some(watch) = watch else {
            self.schedule_scan(doc.interval_seconds * 1000, actions);
            return;
        };
        let packet_b64 = watch
            .query
            .as_ref()
            .map(|q| q.packet.as_str())
            .unwrap_or("");
        let bytes = match validate_query_packet(packet_b64) {
            Ok(bytes) => bytes,
            Err(err) => {
                self.start_after = Some(watch.id);
                self.cancel(actions);
                self.record_error(err.to_string(), actions);
                self.schedule_scan(
                    RETRY_MIN_DELAY_MS.max(doc.interval_seconds * 1000),
                    actions,
                );
                return;
            }
        };

        self.next_scan_id = self.next_scan_id.wrapping_add(1);
        let scan_id = self.next_scan_id;
        self.current = Some(ActiveScan {
            id: scan_id,
            watch,
            page: 0,
            page_count: None,
            found: IndexMap::new(),
            pages: HashSet::new(),
            awaiting: true,
            pending: VecDeque::new(),
            detail: None,
        });
        self.schedule_slot(
            TimerSlot::Timeout,
            REQUEST_TIMEOUT_MS,
            TimerAction::SearchTimeout { scan_id },
            actions,
        );
        actions
            .packets
            .push(OutgoingPacket::SearchRaw { scan_id, bytes });
    }

    fn fail(&mut self, scan_id: u64, message: String, actions: &mut Actions) {
        if self.current.as_ref().is_none_or(|c| c.id != scan_id) {
            return;
        }
        self.announce_current(actions);
        if let Some(current) = &self.current {
            self.start_after = Some(current.watch.id);
        }
        self.cancel(actions);
        self.record_error(message, actions);
        let interval_ms = self
            .doc()
            .map(|d| d.interval_seconds * 1000)
            .unwrap_or(60_000);
        self.schedule_scan(RETRY_MIN_DELAY_MS.max(interval_ms), actions);
    }

    fn manual_query(&mut self, packet: &[u8], actions: &mut Actions) -> Result<()> {
        self.set_busy(true, actions);
        let Some(id) = self.learning else {
            return Ok(());
        };
        ensure!(
            packet.len() >= 4
                && packet.len() <= u16::MAX as usize
                && u16::from_le_bytes([packet[0], packet[1]]) as usize == packet.len(),
            "The native broker search packet is invalid."
        );
        self.candidate = Some(LearningCandidate {
            id,
            packet: STANDARD.encode(packet),
            scope: self.scope.clone(),
        });
        actions.messages.push(format!(
            "Search captured for item {id}. If this was the exact item search you intended, use bw confirm."
        ));
        Ok(())
    }

    fn confirm(&mut self, actions: &mut Actions) -> Result<()> {
        let Some(candidate) = self.candidate.clone() else {
            anyhow::bail!("Search the watched item in the broker before using bw confirm.");
        };
        ensure!(
            self.learning == Some(candidate.id) && candidate.scope == self.scope,
            "Search the watched item in the broker before using bw confirm."
        );
        self.update_settings(|doc| {
            let Some(watch) = doc.watches.iter_mut().find(|w| w.id == candidate.id) else {
                anyhow::bail!("The watched item was removed.");
            };
            watch.query = Some(SavedQuery {
                packet: candidate.packet.clone(),
                scope: candidate.scope.clone(),
            });
            Ok(())
        })?;
        self.learning = None;
        self.candidate = None;
        actions.messages.push(format!(
            "Search saved for item {}. Close the broker to start watching.",
            candidate.id
        ));
        self.schedule_scan(REQUEST_GAP_MS, actions);
        Ok(())
    }

    fn result(
        &mut self,
        event: &BTreeMap<String, FieldValue>,
        actions: &mut Actions,
    ) -> ParsedHookOutcome {
        let Some(scan_id) = self.current.as_ref().map(|c| c.id) else {
            let now = self.now();
            if now < self.resume_not_before {
                self.resume_not_before = now.saturating_add(REQUEST_TIMEOUT_MS);
                self.schedule_scan(REQUEST_GAP_MS, actions);
            }
            return ParsedHookOutcome::Pass;
        };

        let watch = self.current.as_ref().unwrap().watch.clone();
        if !self.is_active(&watch) {
            self.cancel(actions);
            self.schedule_scan(REQUEST_GAP_MS, actions);
            return ParsedHookOutcome::Silenced;
        }

        let page_raw = as_i32(event.get("page")).unwrap_or(-1);
        let page_count_raw = as_i32(event.get("pageCount")).unwrap_or(-1);
        {
            let current = self.current.as_ref().unwrap();
            if !current.awaiting
                || page_raw < 0
                || page_raw as u32 != current.page
                || current.pages.contains(&(page_raw as u32))
            {
                return ParsedHookOutcome::Silenced;
            }
        }
        if page_count_raw < 0
            || page_count_raw > MAX_PAGE_COUNT
            || page_raw < 0
            || (page_count_raw > 0 && page_raw >= page_count_raw)
        {
            self.fail(scan_id, "Unexpected broker page numbering.".into(), actions);
            return ParsedHookOutcome::Silenced;
        }
        let page_u32 = page_raw as u32;
        let page_count_u32 = page_count_raw as u32;
        if let Some(prev_count) = self.current.as_ref().unwrap().page_count {
            if prev_count != page_count_u32 {
                self.fail(
                    scan_id,
                    "The broker listing changed during pagination. The scan will restart.".into(),
                    actions,
                );
                return ParsedHookOutcome::Silenced;
            }
        }

        self.cancel_slot(TimerSlot::Timeout, actions);
        let listings = match event.get("listings") {
            Some(FieldValue::Array(items)) => items.as_slice(),
            _ => &[],
        };
        let scope = self.scope.clone();
        let watch_id = watch.id;
        let has_rules = watch.rules.is_some();

        let current = self.current.as_mut().unwrap();
        current.awaiting = false;
        current.page_count = Some(page_count_u32);
        current.pages.insert(page_u32);

        for entry in listings {
            let FieldValue::Object(obj) = entry else {
                continue;
            };
            let Some(item_id) = as_u32(obj.get("item")) else {
                continue;
            };
            if item_id != watch_id {
                continue;
            }
            let Some(quantity) = as_i32(obj.get("quantity")) else {
                continue;
            };
            if quantity <= 0 {
                continue;
            }
            let Some(listing_id) = as_u32(obj.get("listing")) else {
                continue;
            };
            let offline = as_i32(obj.get("offline")).unwrap_or(0) != 0;
            let price = if offline {
                as_i64(obj.get("buyout"))
            } else {
                as_i64(obj.get("price"))
            };
            let Some(price) = price.filter(|&p| p >= 0) else {
                continue;
            };
            let key = format!("{scope}:{item_id}:{listing_id}:{quantity}:{price}");
            if self.seen.contains(&key) || current.found.contains_key(&key) {
                continue;
            }
            let unk2 = as_u32(obj.get("unk2")).unwrap_or(0);
            let unk3 = as_i32(obj.get("unk3")).unwrap_or(0);
            let seller = match obj.get("name") {
                Some(FieldValue::String(s)) => s.clone(),
                _ => String::new(),
            };
            let row = ListingRow {
                listing: listing_id,
                unk2,
                unk3,
                item: item_id,
                quantity,
                total: price,
                page: page_u32 + 1,
                name: seller,
            };
            if has_rules {
                current.pending.push_back(PendingListing { key, listing: row });
            } else {
                current.found.insert(key, row);
            }
        }

        self.next_detail(scan_id, actions);
        ParsedHookOutcome::Silenced
    }

    fn next_detail(&mut self, scan_id: u64, actions: &mut Actions) {
        let Some(watch) = self
            .current
            .as_ref()
            .filter(|c| c.id == scan_id)
            .map(|c| c.watch.clone())
        else {
            return;
        };
        if !self.is_active(&watch) {
            self.cancel(actions);
            self.schedule_scan(REQUEST_GAP_MS, actions);
            return;
        }
        self.prune_tooltips();
        let self_name = self.self_name();
        let protocol_version = self.protocol_version;

        loop {
            let candidate = self
                .current
                .as_mut()
                .and_then(|c| c.pending.pop_front());
            let Some(candidate) = candidate else {
                break;
            };
            let request = build_request(protocol_version, &candidate.listing, self_name.as_deref());
            let Some(request) = request else {
                self.detail_unavailable(actions);
                continue;
            };
            let detail_key = request.dbid;
            if self.retired_tooltips.contains_key(&detail_key) {
                self.detail_unavailable(actions);
                continue;
            }
            if let Some(current) = self.current.as_mut() {
                current.detail = Some(ActiveDetail {
                    notification_key: candidate.key,
                    listing: candidate.listing,
                    request,
                    key: detail_key,
                    sent: false,
                });
            }
            self.schedule_slot(
                TimerSlot::Scan,
                REQUEST_GAP_MS,
                TimerAction::SendDetail {
                    scan_id,
                    detail_key,
                },
                actions,
            );
            return;
        }

        self.finish_page(scan_id, actions);
    }

    fn send_detail_due(&mut self, scan_id: u64, detail_key: u64, actions: &mut Actions) {
        let Some(watch) = self
            .current
            .as_ref()
            .filter(|c| {
                c.id == scan_id && c.detail.as_ref().is_some_and(|d| d.key == detail_key && !d.sent)
            })
            .map(|c| c.watch.clone())
        else {
            return;
        };
        if !self.is_active(&watch) {
            self.cancel(actions);
            self.schedule_scan(REQUEST_GAP_MS, actions);
            return;
        }
        let request = {
            let current = self.current.as_mut().unwrap();
            let detail = current.detail.as_mut().unwrap();
            detail.sent = true;
            detail.request.clone()
        };
        self.schedule_slot(
            TimerSlot::Timeout,
            REQUEST_TIMEOUT_MS,
            TimerAction::DetailTimeout {
                scan_id,
                detail_key,
            },
            actions,
        );
        actions.packets.push(OutgoingPacket::TooltipRequest {
            scan_id,
            detail_key,
            request,
        });
    }

    fn finish_detail(
        &mut self,
        scan_id: u64,
        event: Option<&BTreeMap<String, FieldValue>>,
        actions: &mut Actions,
    ) {
        let Some((watch, detail)) = self
            .current
            .as_mut()
            .filter(|c| c.id == scan_id)
            .and_then(|c| c.detail.take().map(|d| (c.watch.clone(), d)))
        else {
            return;
        };
        self.cancel_slot(TimerSlot::Timeout, actions);
        self.retire_tooltip(detail.key, detail.listing.item);

        let decoded = event.and_then(|ev| decode_detail(watch.id, ev));
        match decoded {
            None => self.detail_unavailable(actions),
            Some(decoded) => {
                self.checked += 1;
                let matched = match &watch.rules {
                    Some(rules) => matches_rules(rules, &decoded),
                    None => true,
                };
                if matched {
                    if let Some(current) = self.current.as_mut() {
                        current
                            .found
                            .insert(detail.notification_key, detail.listing);
                    }
                }
            }
        }
        self.next_detail(scan_id, actions);
    }

    fn detail_unavailable(&mut self, actions: &mut Actions) {
        self.unverified += 1;
        if self.detail_warned {
            return;
        }
        self.detail_warned = true;
        actions.warnings.push(
            "Broker Watcher: some item details could not be verified; retrying next scan.".into(),
        );
    }

    fn retire_tooltip(&mut self, key: u64, item: u32) {
        self.prune_tooltips();
        self.retired_tooltips.insert(
            key,
            RetiredTooltip {
                item,
                until: self.now().saturating_add(RETIRED_TOOLTIP_TTL_MS),
            },
        );
        while self.retired_tooltips.len() > MAX_RETIRED_TOOLTIPS {
            self.retired_tooltips.shift_remove_index(0);
        }
    }

    fn prune_tooltips(&mut self) {
        let now = self.now();
        self.retired_tooltips.retain(|_, entry| entry.until > now);
    }

    fn tooltip(
        &mut self,
        event: &BTreeMap<String, FieldValue>,
        actions: &mut Actions,
    ) -> ParsedHookOutcome {
        self.prune_tooltips();
        let Some(key) = tooltip_key_from_event(event) else {
            return ParsedHookOutcome::Pass;
        };
        let dbid = as_u64(event.get("dbid"));
        let dbid2 = as_u64(event.get("dbid2"));
        if dbid.is_none() || dbid != dbid2 {
            return ParsedHookOutcome::Pass;
        }
        let event_item = as_u32(event.get("id"));
        if let Some(current) = &self.current {
            if let Some(detail) = &current.detail {
                if detail.sent && detail.key == key && Some(detail.listing.item) == event_item {
                    let scan_id = current.id;
                    let watch = current.watch.clone();
                    if !self.is_active(&watch) {
                        self.cancel(actions);
                        return ParsedHookOutcome::Silenced;
                    }
                    self.finish_detail(scan_id, Some(event), actions);
                    return ParsedHookOutcome::Silenced;
                }
            }
        }
        if self
            .retired_tooltips
            .get(&key)
            .is_some_and(|entry| Some(entry.item) == event_item)
        {
            return ParsedHookOutcome::Silenced;
        }
        ParsedHookOutcome::Pass
    }

    fn manual_tooltip(&mut self, event: &BTreeMap<String, FieldValue>, actions: &mut Actions) {
        let Some(key) = tooltip_key_from_event(event) else {
            return;
        };
        self.set_busy(true, actions);
        // Real manual hover retains priority over any recently retired background lookup.
        self.retired_tooltips.shift_remove(&key);
    }

    fn finish_page(&mut self, scan_id: u64, actions: &mut Actions) {
        let Some((page, page_count)) = self
            .current
            .as_ref()
            .filter(|c| c.id == scan_id)
            .map(|c| (c.page, c.page_count.unwrap_or(0)))
        else {
            return;
        };
        if page_count == 0 || page + 1 == page_count {
            self.announce_current(actions);
            self.completed += 1;
            self.last_error.clear();
            self.current = None;
            self.schedule_slot(
                TimerSlot::Scan,
                REQUEST_GAP_MS,
                TimerAction::NextItem,
                actions,
            );
        } else {
            self.schedule_slot(
                TimerSlot::Scan,
                REQUEST_GAP_MS,
                TimerAction::SendNextPage { scan_id },
                actions,
            );
        }
    }

    fn send_next_page_due(&mut self, scan_id: u64, actions: &mut Actions) {
        let Some(watch) = self
            .current
            .as_ref()
            .filter(|c| c.id == scan_id)
            .map(|c| c.watch.clone())
        else {
            return;
        };
        if !self.is_active(&watch) {
            self.cancel(actions);
            self.schedule_scan(REQUEST_GAP_MS, actions);
            return;
        }
        let next_page = {
            let current = self.current.as_mut().unwrap();
            current.page += 1;
            current.awaiting = true;
            current.page
        };
        self.schedule_slot(
            TimerSlot::Timeout,
            REQUEST_TIMEOUT_MS,
            TimerAction::SearchTimeout { scan_id },
            actions,
        );
        actions.packets.push(OutgoingPacket::PageRequest {
            scan_id,
            page: next_page,
        });
    }

    fn announce_current(&mut self, actions: &mut Actions) {
        let Some(watch) = self.current.as_ref().map(|c| c.watch.clone()) else {
            return;
        };
        if !self.is_active(&watch) {
            return;
        }
        let to_announce: Vec<(String, ListingRow)> = {
            let current = self.current.as_mut().unwrap();
            current.found.retain(|key, _| !self.seen.contains(key));
            if current.found.is_empty() {
                return;
            }
            std::mem::take(&mut current.found).into_iter().collect()
        };

        let mut recorded_keys = Vec::with_capacity(to_announce.len());
        for (key, listing) in &to_announce {
            let total = i128::from(listing.total);
            let qty = i128::from(listing.quantity);
            let unit = (total + qty - 1) / qty;
            let stack_suffix = if listing.quantity > 1 {
                format!(" ({} items, unit {})", listing.quantity, format_gold(unit))
            } else {
                String::new()
            };
            actions.messages.push(format!(
                "<font color=\"#FFD166\">Available</font> {} | Page {} | Seller: {} | Price: {}{}.",
                html_escape(&watch.name),
                listing.page,
                html_escape(&listing.name),
                format_gold(total),
                stack_suffix
            ));
            recorded_keys.push(key.clone());
        }
        actions.flash = true;
        if let Err(err) = self.seen.record_and_save(&recorded_keys, self.now()) {
            self.record_error(
                format!("Notification history could not be saved: {err}"),
                actions,
            );
        }
    }

    fn is_active(&self, watch: &WatchEntry) -> bool {
        if !self.ready || self.busy || self.capturing || self.learning.is_some() {
            return false;
        }
        let Ok(doc) = self.doc() else {
            return false;
        };
        if !doc.enabled {
            return false;
        }
        doc.watches.iter().any(|item| {
            item.id == watch.id
                && item
                    .query
                    .as_ref()
                    .zip(watch.query.as_ref())
                    .is_some_and(|(a, b)| a.scope == self.scope && a.packet == b.packet)
                && item.rules == watch.rules
        })
    }

    fn update_settings(&self, change: impl FnOnce(&mut SettingsDoc) -> Result<()>) -> Result<()> {
        self.settings.mutate(true, |raw| {
            let mut doc = parse_settings_value(raw)?;
            change(&mut doc)?;
            validate_settings_doc(&doc)?;
            *raw = serde_json::to_value(&doc)?;
            Ok(())
        })
    }

    fn stop_capture(&mut self, reason: &str, actions: &mut Actions) {
        self.cancel_slot(TimerSlot::Capture, actions);
        let Some(file) = self.capture.stop() else {
            return;
        };
        self.capturing = false;
        self.resume_not_before = self.now().saturating_add(REQUEST_TIMEOUT_MS);
        self.schedule_scan(REQUEST_GAP_MS, actions);
        if reason != "unloaded" {
            let label = if reason.is_empty() { "manual" } else { reason };
            actions.messages.push(format!(
                "Capture stopped: {label}. {}",
                html_escape(&file)
            ));
        }
    }

    fn handle_command(&mut self, args: &[String], actions: &mut Actions) -> Result<()> {
        let sub = args
            .first()
            .map(|s| s.to_ascii_lowercase())
            .unwrap_or_else(|| "status".into());
        let arg = args.get(1).map(String::as_str);

        match sub.as_str() {
            "watch" => {
                // Shift + left-clicking an item puts its link in the chat line.
                let id = match arg.and_then(crate::auto_pot::linked_item) {
                    Some(id) => id,
                    None => parse_item_id(arg)?,
                };
                let resolved_name = self.item_name(id);
                self.update_settings(|doc| {
                    if !doc.watches.iter().any(|w| w.id == id) {
                        let entry = preset_for_item(id).unwrap_or(WatchEntry {
                            id,
                            name: resolved_name,
                            rules: None,
                            query: None,
                        });
                        doc.watches.push(entry);
                    }
                    Ok(())
                })?;
                self.cancel(actions);
                self.learning = Some(id);
                self.candidate = None;
                actions.messages.push(format!(
                    "Watching item {id}. Search this exact item once in the broker to learn its search."
                ));
            }
            "confirm" => {
                self.confirm(actions)?;
            }
            "capture" => match arg {
                Some("on") => {
                    self.cancel_slot(TimerSlot::Capture, actions);
                    if self.capture.active() {
                        self.stop_capture("manual", actions);
                    }
                    let file = self.capture.start(
                        self.protocol_version,
                        &self.publisher,
                        &self.server_id,
                        &self.language,
                    )?;
                    self.cancel(actions);
                    self.capturing = true;
                    self.schedule_slot(
                        TimerSlot::Capture,
                        CAPTURE_DURATION_MS,
                        TimerAction::CaptureLimit,
                        actions,
                    );
                    actions.messages.push(format!(
                        "Broker capture ON for 90 seconds. Search and hover the broker item, then use bw capture off. {}",
                        html_escape(&file)
                    ));
                }
                Some("off") => {
                    self.stop_capture("manual", actions);
                }
                _ => {
                    actions.messages.push(format!(
                        "Broker capture {}. Use bw capture on/off.",
                        if self.capture.active() { "ON" } else { "OFF" }
                    ));
                }
            },
            "cancel" => {
                self.learning = None;
                self.candidate = None;
                self.schedule_scan(REQUEST_GAP_MS, actions);
                actions.messages.push("Search learning cancelled.".into());
            }
            "remove" => {
                let id = parse_item_id(arg)?;
                self.update_settings(|doc| {
                    doc.watches.retain(|w| w.id != id);
                    Ok(())
                })?;
                self.cancel(actions);
                if self.learning == Some(id) {
                    self.learning = None;
                    self.candidate = None;
                }
                actions.messages.push(format!("Removed item {id}."));
                self.schedule_scan(REQUEST_GAP_MS, actions);
            }
            "on" | "off" => {
                let enable = sub == "on";
                self.update_settings(|doc| {
                    doc.enabled = enable;
                    Ok(())
                })?;
                self.cancel(actions);
                self.schedule_scan(REQUEST_GAP_MS, actions);
                actions.messages.push(format!(
                    "Watching {}.",
                    if enable { "ON" } else { "OFF" }
                ));
            }
            "interval" => {
                let seconds: u64 = arg
                    .and_then(|s| s.parse::<u64>().ok())
                    .ok_or_else(|| {
                        anyhow::anyhow!("Invalid settings. intervalSeconds must be 10–3600.")
                    })?;
                self.update_settings(|doc| {
                    doc.interval_seconds = seconds;
                    Ok(())
                })?;
                self.cancel(actions);
                self.schedule_scan(REQUEST_GAP_MS, actions);
                actions
                    .messages
                    .push(format!("Scan interval {seconds} seconds."));
            }
            "reload" => {
                self.settings
                    .reload_validated(validate_settings_value)?;
                self.cancel(actions);
                self.schedule_scan(REQUEST_GAP_MS, actions);
                actions.messages.push("Settings reloaded.".into());
            }
            "scan" => {
                self.scan(actions);
                let doc = self.doc()?;
                let msg = if !self.ready {
                    "Scan waiting for login."
                } else if !doc.enabled {
                    "Watching is OFF. Use bw on."
                } else if self.learning.is_some() {
                    "Finish search learning with bw confirm, or use bw cancel."
                } else if self.busy {
                    "Scan waiting for the broker window to close."
                } else if self.capturing {
                    "Scan paused for broker capture."
                } else if self.now() < self.resume_not_before {
                    "Scan waiting for outstanding broker responses."
                } else if self.current.is_some() {
                    "Scan running."
                } else {
                    "No learned searches available for this server."
                };
                actions.messages.push(msg.into());
            }
            "list" => {
                let doc = self.doc()?;
                if doc.watches.is_empty() {
                    actions.messages.push("The watch list is empty.".into());
                } else {
                    for watch in &doc.watches {
                        let readiness = if watch
                            .query
                            .as_ref()
                            .is_some_and(|q| q.scope == self.scope)
                        {
                            "ready"
                        } else {
                            "search needs learning"
                        };
                        actions.messages.push(format!(
                            "{} [{}] — {}",
                            html_escape(&watch.name),
                            watch.id,
                            readiness
                        ));
                    }
                }
            }
            "status" => {
                let doc = self.doc()?;
                let activity = if !self.ready {
                    "waiting for login".into()
                } else if self.busy {
                    "manual broker open".into()
                } else if let Some(id) = self.learning {
                    format!("learning item {id}")
                } else if self.capturing {
                    "capturing broker packets".into()
                } else if self.current.is_some() {
                    "scanning".into()
                } else {
                    "idle".into()
                };
                actions.messages.push(format!(
                    "Watching {} | items {} | interval {}s | {} | completed searches {} | details checked {} | details unverified {}",
                    if doc.enabled { "ON" } else { "OFF" },
                    doc.watches.len(),
                    doc.interval_seconds,
                    activity,
                    self.completed,
                    self.checked,
                    self.unverified
                ));
                if !self.last_error.is_empty() {
                    actions
                        .messages
                        .push("Last scan failed. Check Toolbox console.".into());
                }
            }
            _ => {
                actions.messages.push(
                    "bw watch <ID> | confirm | cancel | remove <ID> | list | on | off | scan | interval <seconds> | reload | status | capture on/off"
                        .into(),
                );
            }
        }
        Ok(())
    }
}

fn parse_item_id(argument: Option<&str>) -> Result<u32> {
    let text = argument.unwrap_or("").trim();
    ensure!(
        !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit()),
        "Use a numeric item ID."
    );
    let id: u32 = text.parse().map_err(|_| anyhow::anyhow!("Use a numeric item ID."))?;
    ensure!(id >= 1, "Use a numeric item ID.");
    Ok(id)
}

#[cfg(windows)]
fn flash_game_window(pid: u32) {
    if pid == 0 {
        return;
    }
    use std::mem::size_of;
    use windows_sys::Win32::{
        Foundation::{HWND, LPARAM},
        UI::WindowsAndMessaging::{
            EnumWindows, FlashWindowEx, GetWindow, GetWindowThreadProcessId, IsWindowVisible,
            FLASHWINFO, FLASHW_ALL, FLASHW_TIMERNOFG, GW_OWNER,
        },
    };
    struct Search {
        pid: u32,
        hwnd: HWND,
    }
    unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> i32 {
        let search = &mut *(lparam as *mut Search);
        let mut window_pid: u32 = 0;
        GetWindowThreadProcessId(hwnd, &mut window_pid);
        if window_pid == search.pid && IsWindowVisible(hwnd) != 0 && GetWindow(hwnd, GW_OWNER).is_null() {
            search.hwnd = hwnd;
            return 0;
        }
        1
    }
    let mut search = Search {
        pid,
        hwnd: std::ptr::null_mut(),
    };
    unsafe {
        EnumWindows(Some(enum_proc), &mut search as *mut Search as LPARAM);
        if !search.hwnd.is_null() {
            let mut info = FLASHWINFO {
                cbSize: size_of::<FLASHWINFO>() as u32,
                hwnd: search.hwnd,
                dwFlags: FLASHW_ALL | FLASHW_TIMERNOFG,
                uCount: 3,
                dwTimeout: 0,
            };
            let _ = FlashWindowEx(&mut info);
        }
    }
}

#[cfg(not(windows))]
fn flash_game_window(_pid: u32) {}

struct Driver {
    state: Arc<Mutex<WatcherState>>,
    runtime: Runtime,
    owner: Owner,
    chat: Arc<Chat>,
    prefix: String,
    game_pid: u32,
}

impl Driver {
    fn apply(self: &Arc<Self>, dispatch: &mut Dispatch, mut actions: Actions) {
        let mut runtime = self.runtime.clone();
        let mut queue = VecDeque::new();
        queue.push_back(std::mem::take(&mut actions));

        while let Some(batch) = queue.pop_front() {
            for timer_id in batch.cancel_timers {
                runtime.cancel_timer(timer_id);
            }
            for warning in batch.warnings {
                self.chat.log_with_level(Level::Error, &warning);
            }
            for message in batch.messages {
                let _ = self.chat.message(dispatch, Some(&self.prefix), &message);
            }
            if batch.flash {
                flash_game_window(self.game_pid);
            }
            for (slot, delay_ms, token, action) in batch.schedule_timers {
                let driver = Arc::clone(self);
                let result = runtime.timer(&self.owner, delay_ms, None, move |_, dispatch, _| {
                    driver.on_timer(slot, token, action, dispatch);
                    Ok(())
                });
                if let Ok(timer_id) = result {
                    let stale = self.state.lock().unwrap().bind_timer_id(slot, token, timer_id);
                    if let Some(stale_id) = stale {
                        runtime.cancel_timer(stale_id);
                    }
                }
            }
            for packet in batch.packets {
                let mut follow_up = Actions::default();
                match packet {
                    OutgoingPacket::SearchRaw { scan_id, mut bytes } => {
                        let send_res: Result<()> = (|| {
                            let code = dispatch.opcode_for_name(SEARCH).ok_or_else(|| {
                                anyhow::anyhow!("Search opcode is unavailable for this protocol.")
                            })?;
                            bytes[2..4].copy_from_slice(&code.to_le_bytes());
                            ensure!(
                                dispatch.write_raw_packet(true, bytes)?,
                                "Search packet could not be sent."
                            );
                            Ok(())
                        })();
                        if let Err(err) = send_res {
                            self.state
                                .lock()
                                .unwrap()
                                .fail(scan_id, err.to_string(), &mut follow_up);
                        }
                    }
                    OutgoingPacket::PageRequest { scan_id, page } => {
                        let fields = BTreeMap::from([("page".into(), FieldValue::UInt32(page))]);
                        let send_res = dispatch
                            .write_message(true, PAGE, Some(1), &fields)
                            .and_then(|ok| {
                                ensure!(ok, "The next broker page could not be sent.");
                                Ok(())
                            });
                        if let Err(err) = send_res {
                            self.state
                                .lock()
                                .unwrap()
                                .fail(scan_id, err.to_string(), &mut follow_up);
                        }
                    }
                    OutgoingPacket::TooltipRequest {
                        scan_id,
                        detail_key,
                        request,
                    } => {
                        let sent = dispatch
                            .write_message(
                                true,
                                "C_SHOW_ITEM_TOOLTIP_EX",
                                Some(4),
                                &request.to_fields(),
                            )
                            .unwrap_or(false);
                        if !sent {
                            let mut st = self.state.lock().unwrap();
                            if st
                                .current
                                .as_ref()
                                .is_some_and(|c| c.id == scan_id && c.detail.as_ref().is_some_and(|d| d.key == detail_key))
                            {
                                st.finish_detail(scan_id, None, &mut follow_up);
                            }
                        }
                    }
                }
                if !follow_up.cancel_timers.is_empty()
                    || !follow_up.schedule_timers.is_empty()
                    || !follow_up.packets.is_empty()
                    || !follow_up.messages.is_empty()
                    || !follow_up.warnings.is_empty()
                    || follow_up.flash
                {
                    queue.push_back(follow_up);
                }
            }
        }
    }

    fn on_timer(self: &Arc<Self>, slot: TimerSlot, token: u64, action: TimerAction, dispatch: &mut Dispatch) {
        let mut actions = Actions::default();
        {
            let mut st = self.state.lock().unwrap();
            let valid = match slot {
                TimerSlot::Scan => st.scan_token == token,
                TimerSlot::Timeout => st.timeout_token == token,
                TimerSlot::Capture => st.capture_token == token,
            };
            if !valid {
                return;
            }
            match slot {
                TimerSlot::Scan => st.scan_timer = None,
                TimerSlot::Timeout => st.timeout_timer = None,
                TimerSlot::Capture => st.capture_timer = None,
            }
            match action {
                TimerAction::Scan => st.scan(&mut actions),
                TimerAction::NextItem => {
                    if st.current.is_none() {
                        st.next_item(&mut actions);
                    }
                }
                TimerAction::SendDetail {
                    scan_id,
                    detail_key,
                } => st.send_detail_due(scan_id, detail_key, &mut actions),
                TimerAction::SendNextPage { scan_id } => st.send_next_page_due(scan_id, &mut actions),
                TimerAction::SearchTimeout { scan_id } => {
                    st.fail(
                        scan_id,
                        "The broker did not answer within 10 seconds.".into(),
                        &mut actions,
                    );
                }
                TimerAction::DetailTimeout {
                    scan_id,
                    detail_key,
                } => {
                    if st
                        .current
                        .as_ref()
                        .is_some_and(|c| c.id == scan_id && c.detail.as_ref().is_some_and(|d| d.key == detail_key))
                    {
                        st.finish_detail(scan_id, None, &mut actions);
                    }
                }
                TimerAction::CaptureLimit => {
                    st.stop_capture("90-second limit", &mut actions);
                }
            }
        }
        self.apply(dispatch, actions);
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
    let settings = services.settings.get("broker-watcher")?;
    validate_settings_value(&settings.data_shared())?;

    let mod_dir: PathBuf = root.join("modules").join("broker-watcher");
    let seen = SeenStore::open(&mod_dir, clock())?;

    let (scope, server_id, language) = resolve_scope(services, dispatch.protocol_version);
    let prefix = services.label("broker-watcher", "Broker Watcher");
    let game_pid = services.client.as_ref().map(|c| c.game_pid).unwrap_or(0);

    let state = Arc::new(Mutex::new(WatcherState {
        settings: settings.clone(),
        seen,
        model: services.model.clone(),
        clock,
        protocol_version: dispatch.protocol_version,
        publisher: services.publisher.clone(),
        server_id,
        language,
        scope,
        player_name: None,
        ready: false,
        busy: false,
        capturing: false,
        broker_contract: None,
        current: None,
        next_scan_id: 0,
        queue: VecDeque::new(),
        learning: None,
        candidate: None,
        start_after: None,
        resume_not_before: 0,
        last_error: String::new(),
        completed: 0,
        unverified: 0,
        checked: 0,
        detail_warned: false,
        retired_tooltips: IndexMap::new(),
        scan_timer: None,
        scan_token: 0,
        timeout_timer: None,
        timeout_token: 0,
        capture_timer: None,
        capture_token: 0,
        capture: Capture::new(mod_dir),
    }));

    let driver = Arc::new(Driver {
        state: Arc::clone(&state),
        runtime: runtime.clone(),
        owner: owner.clone(),
        chat: Arc::clone(&chat),
        prefix,
        game_pid,
    });

    let capture_opts = HookOptions {
        order: f64::MIN,
        filter: HookFilter {
            fake: Some(false),
            silenced: None,
            ..Default::default()
        },
        once: false,
    };
    for packet_name in CAPTURE_PACKETS {
        if dispatch.opcode_for_name(packet_name).is_none() {
            continue;
        }
        let d = Arc::clone(&driver);
        runtime.hook_raw(
            owner,
            dispatch,
            packet_name,
            capture_opts,
            move |dispatch, _code, raw, incoming, _fake, _meta| {
                let active = d.state.lock().unwrap().capture.active();
                if !active {
                    return RawHookOutcome::Pass;
                }
                let mut version = None;
                let mut parsed = None;
                let mut parse_error = None;
                if let Ok((ver, compiled)) = dispatch.get_compiled_definition(packet_name, None) {
                    version = Some(ver);
                    match compiled.parse(raw) {
                        Ok(fields) => {
                            parsed = Some(Value::Object(crate::game_model::packet(&fields)));
                        }
                        Err(err) => {
                            parse_error = Some(err.to_string());
                        }
                    }
                }
                let mut record = json!({
                    "packet": packet_name,
                    "incoming": incoming,
                    "raw": STANDARD.encode(raw),
                });
                if let Some(v) = version {
                    record["version"] = json!(v);
                }
                if let Some(p) = parsed {
                    record["parsed"] = p;
                }
                if let Some(err) = parse_error {
                    record["parseError"] = json!(err);
                }
                let mut actions = Actions::default();
                {
                    let mut st = d.state.lock().unwrap();
                    if let Some((reason, file)) = st.capture.write_record(record) {
                        st.cancel_slot(TimerSlot::Capture, &mut actions);
                        st.capturing = false;
                        st.resume_not_before = st.now().saturating_add(REQUEST_TIMEOUT_MS);
                        st.schedule_scan(REQUEST_GAP_MS, &mut actions);
                        actions.messages.push(format!(
                            "Capture stopped: {reason}. {}",
                            html_escape(&file)
                        ));
                    }
                }
                d.apply(dispatch, actions);
                RawHookOutcome::Pass
            },
        )?;
    }

    let native_opts = HookOptions {
        order: f64::MAX,
        filter: HookFilter {
            fake: Some(false),
            silenced: Some(false),
            ..Default::default()
        },
        once: false,
    };
    let visible_opts = HookOptions {
        order: f64::MAX,
        filter: HookFilter {
            fake: None,
            silenced: Some(false),
            ..Default::default()
        },
        once: false,
    };
    let consume_opts = HookOptions {
        order: -100.0,
        filter: HookFilter {
            fake: Some(false),
            silenced: Some(false),
            ..Default::default()
        },
        once: false,
    };

    if dispatch.opcode_for_name(SEARCH).is_some() {
        let d = Arc::clone(&driver);
        runtime.hook_raw(
            owner,
            dispatch,
            SEARCH,
            native_opts,
            move |dispatch, _code, raw, _incoming, _fake, _meta| {
                let mut actions = Actions::default();
                {
                    let mut st = d.state.lock().unwrap();
                    if let Err(err) = st.manual_query(raw, &mut actions) {
                        st.record_error(err.to_string(), &mut actions);
                    }
                }
                d.apply(dispatch, actions);
                RawHookOutcome::Pass
            },
        )?;
    }

    for packet_name in BUSY_RAW_PACKETS {
        if dispatch.opcode_for_name(packet_name).is_none() {
            continue;
        }
        let d = Arc::clone(&driver);
        runtime.hook_raw(
            owner,
            dispatch,
            packet_name,
            native_opts,
            move |dispatch, _code, _raw, _incoming, _fake, _meta| {
                let mut actions = Actions::default();
                d.state.lock().unwrap().set_busy(true, &mut actions);
                d.apply(dispatch, actions);
                RawHookOutcome::Pass
            },
        )?;
    }

    if dispatch.opcode_for_name("S_NPC_MENU_SELECT").is_some() {
        let d = Arc::clone(&driver);
        runtime.hook_parsed(
            owner,
            dispatch,
            "S_NPC_MENU_SELECT",
            1,
            visible_opts,
            move |dispatch, event, _fake, _meta| {
                if as_i32(event.get("type")) == Some(BROKER_CONTRACT_TYPE) {
                    let mut actions = Actions::default();
                    d.state.lock().unwrap().set_busy(true, &mut actions);
                    d.apply(dispatch, actions);
                }
                ParsedHookOutcome::Pass
            },
        )?;
    }

    if dispatch.opcode_for_name("S_REQUEST_CONTRACT").is_some() {
        let d = Arc::clone(&driver);
        runtime.hook_parsed(
            owner,
            dispatch,
            "S_REQUEST_CONTRACT",
            1,
            visible_opts,
            move |dispatch, event, _fake, _meta| {
                if as_i32(event.get("type")) == Some(BROKER_CONTRACT_TYPE) {
                    let contract_id = as_i32(event.get("id"));
                    let mut actions = Actions::default();
                    {
                        let mut st = d.state.lock().unwrap();
                        st.broker_contract = contract_id;
                        st.set_busy(true, &mut actions);
                    }
                    d.apply(dispatch, actions);
                }
                ParsedHookOutcome::Pass
            },
        )?;
    }

    for packet_name in CONTRACT_CLOSE_PACKETS {
        if dispatch.opcode_for_name(packet_name).is_none() {
            continue;
        }
        let d = Arc::clone(&driver);
        runtime.hook_parsed(
            owner,
            dispatch,
            packet_name,
            1,
            visible_opts,
            move |dispatch, event, _fake, _meta| {
                if as_i32(event.get("type")) != Some(BROKER_CONTRACT_TYPE) {
                    return ParsedHookOutcome::Pass;
                }
                let contract_id = as_i32(event.get("id"));
                let mut actions = Actions::default();
                {
                    let mut st = d.state.lock().unwrap();
                    if st.broker_contract.is_some() && st.broker_contract != contract_id {
                        return ParsedHookOutcome::Pass;
                    }
                    st.broker_contract = None;
                    st.set_busy(false, &mut actions);
                }
                d.apply(dispatch, actions);
                ParsedHookOutcome::Pass
            },
        )?;
    }

    if dispatch.opcode_for_name("C_TRADE_BROKER_CLOSE").is_some() {
        let d = Arc::clone(&driver);
        runtime.hook_raw(
            owner,
            dispatch,
            "C_TRADE_BROKER_CLOSE",
            visible_opts,
            move |dispatch, _code, _raw, _incoming, _fake, _meta| {
                let mut actions = Actions::default();
                {
                    let mut st = d.state.lock().unwrap();
                    st.broker_contract = None;
                    st.set_busy(false, &mut actions);
                }
                d.apply(dispatch, actions);
                RawHookOutcome::Pass
            },
        )?;
    }

    if dispatch
        .opcode_for_name("S_TRADE_BROKER_WAITING_ITEM_LIST")
        .is_some()
    {
        let d = Arc::clone(&driver);
        runtime.hook_parsed(
            owner,
            dispatch,
            "S_TRADE_BROKER_WAITING_ITEM_LIST",
            1,
            consume_opts,
            move |dispatch, event, _fake, _meta| {
                let mut actions = Actions::default();
                let outcome = d.state.lock().unwrap().result(event, &mut actions);
                d.apply(dispatch, actions);
                outcome
            },
        )?;
    }

    if dispatch.opcode_for_name("C_SHOW_ITEM_TOOLTIP_EX").is_some() {
        let d = Arc::clone(&driver);
        runtime.hook_parsed(
            owner,
            dispatch,
            "C_SHOW_ITEM_TOOLTIP_EX",
            4,
            native_opts,
            move |dispatch, event, _fake, _meta| {
                let mut actions = Actions::default();
                d.state.lock().unwrap().manual_tooltip(event, &mut actions);
                d.apply(dispatch, actions);
                ParsedHookOutcome::Pass
            },
        )?;
    }

    if dispatch.opcode_for_name("S_SHOW_ITEM_TOOLTIP").is_some() {
        let d = Arc::clone(&driver);
        runtime.hook_parsed(
            owner,
            dispatch,
            "S_SHOW_ITEM_TOOLTIP",
            14,
            consume_opts,
            move |dispatch, event, _fake, _meta| {
                let mut actions = Actions::default();
                let outcome = d.state.lock().unwrap().tooltip(event, &mut actions);
                d.apply(dispatch, actions);
                outcome
            },
        )?;
    }

    if dispatch.opcode_for_name("S_LOGIN").is_some() {
        let version = if dispatch.major_patch_version >= 114 {
            15
        } else {
            14
        };
        let d = Arc::clone(&driver);
        runtime.hook_parsed_readonly(
            owner,
            dispatch,
            "S_LOGIN",
            version,
            HookOptions {
                order: -100.0,
                filter: HookFilter {
                    fake: None,
                    silenced: None,
                    ..Default::default()
                },
                once: false,
            },
            move |_, event, _, _| {
                if let Some(FieldValue::String(name)) = event.get("name") {
                    if !name.is_empty() {
                        d.state.lock().unwrap().player_name = Some(name.clone());
                    }
                }
                None
            },
        )?;
    }

    // Lifecycle listeners (game.enter_game / leave_game / enter_loading_screen / leave_loading_screen).
    {
        let d = Arc::clone(&driver);
        let game = services.game.clone();
        runtime.on(owner, "game.enter_game", false, move |_, dispatch, _| {
            let ready = !game.snapshot().loading;
            let mut actions = Actions::default();
            d.state.lock().unwrap().set_ready(ready, &mut actions);
            d.apply(dispatch, actions);
            Ok(())
        })?;
    }
    {
        let d = Arc::clone(&driver);
        runtime.on(owner, "game.leave_game", false, move |_, dispatch, _| {
            let mut actions = Actions::default();
            {
                let mut st = d.state.lock().unwrap();
                st.player_name = None;
                st.stop_capture("logout", &mut actions);
                st.set_ready(false, &mut actions);
            }
            d.apply(dispatch, actions);
            Ok(())
        })?;
    }
    {
        let d = Arc::clone(&driver);
        runtime.on(
            owner,
            "game.enter_loading_screen",
            false,
            move |_, dispatch, _| {
                let mut actions = Actions::default();
                d.state.lock().unwrap().set_ready(false, &mut actions);
                d.apply(dispatch, actions);
                Ok(())
            },
        )?;
    }
    {
        let d = Arc::clone(&driver);
        runtime.on(
            owner,
            "game.leave_loading_screen",
            false,
            move |_, dispatch, _| {
                let mut actions = Actions::default();
                d.state.lock().unwrap().set_ready(true, &mut actions);
                d.apply(dispatch, actions);
                Ok(())
            },
        )?;
    }

    // Commands: /8 bw ... and /8 brokerwatch ...
    {
        let d = Arc::clone(&driver);
        runtime.register_command(owner, &["bw", "brokerwatch"], move |_, dispatch, args| {
            let mut actions = Actions::default();
            {
                let mut st = d.state.lock().unwrap();
                if let Err(err) = st.handle_command(args, &mut actions) {
                    st.record_error(err.to_string(), &mut actions);
                }
            }
            d.apply(dispatch, actions);
            Ok(Value::Null)
        })?;
    }

    // Initialize ready state if loaded/reloaded while already in-game.
    let snap = services.game.snapshot();
    if snap.state == GameLifecycleState::Ingame && !snap.loading {
        let mut actions = Actions::default();
        driver.state.lock().unwrap().set_ready(true, &mut actions);
        driver.apply(dispatch, actions);
    }

    let cleanup_state = Arc::clone(&state);
    let cleanup_runtime = runtime.clone();
    let poll_driver = Arc::clone(&driver);
    let poll_settings = Arc::clone(&settings);
    let last_rev = AtomicU64::new(settings.revision());
    let save_state_ref = Arc::clone(&state);
    let restore_state_ref = Arc::clone(&state);
    Ok(Port {
        owner: owner.clone(),
        settings: Some(settings),
        save: false,
        cleanup: Some(Arc::new(move || {
            let mut actions = Actions::default();
            {
                let mut st = cleanup_state.lock().unwrap();
                st.stop_capture("unloaded", &mut actions);
                st.cancel(&mut actions);
                st.ready = false;
            }
            let mut rt = cleanup_runtime.clone();
            for timer_id in actions.cancel_timers {
                rt.cancel_timer(timer_id);
            }
        })),
        poll: Some(Arc::new(move |dispatch| {
            let rev = poll_settings.revision();
            if last_rev.swap(rev, Ordering::AcqRel) == rev {
                return Ok(());
            }
            let mut actions = Actions::default();
            {
                let mut st = poll_driver.state.lock().unwrap();
                let doc = st.doc().ok();
                let enabled = doc.as_ref().is_some_and(|doc| doc.enabled);
                // The item being learned can be removed outside this game. Waiting
                // for its search would then keep every other item paused.
                if let (Some(id), Some(doc)) = (st.learning, &doc) {
                    if !doc.watches.iter().any(|watch| watch.id == id) {
                        st.learning = None;
                        st.candidate = None;
                    }
                }
                if !enabled {
                    st.cancel(&mut actions);
                } else if st.ready && !st.busy && !st.capturing && st.learning.is_none() && st.current.is_none() {
                    st.schedule_scan(REQUEST_GAP_MS, &mut actions);
                }
            }
            poll_driver.apply(dispatch, actions);
            Ok(())
        })),
        save_state: Some(Arc::new(move || {
            save_state_ref.lock().unwrap().state_snapshot_for_reload()
        })),
        restore_state: Some(Arc::new(move |value| {
            restore_state_ref.lock().unwrap().restore_from_reload(&value);
        })),
    })
}
