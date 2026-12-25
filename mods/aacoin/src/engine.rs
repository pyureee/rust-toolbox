use crate::{parse_threshold_str, parse_threshold_value, DEFAULT_THRESHOLD, ID};
use anyhow::{Context, Result};
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    path::Path,
    sync::{
        atomic::{AtomicU32, AtomicU64, Ordering},
        Arc, Mutex,
    },
};
use toolbox_plugin::{
    chat::Chat,
    game_model::{Container, Model},
    ports::{Millis, Port, Services},
    runtime::{Owner, Runtime},
    settings::Settings,
    Dispatch, FieldValue, HookOptions, Name, RawHookOutcome, Vec3,
};

// 400-point Adventure Coin variants used by patch 100.02/11.18 data, checked in priority order.
const COIN_ITEM_IDS: [u64; 4] = [205117, 205118, 205119, 160867];
const USE_COOLDOWN_MS: u64 = 15_000;
const CREDIT_FRESH_MS: u64 = 30_000;
const MAX_CREDITS: u32 = 100_000;
const NO_CREDITS: u32 = u32::MAX;

#[derive(Default)]
struct State {
    last_credits: Option<u32>,
    last_credits_at: u64,
    last_used_credit_value: Option<u32>,
    last_use_at: Option<u64>,
    pending_use: bool,
    retry_timer: Option<u64>,
    player_loc: Option<Vec3>,
    player_w: f64,
    destroyed: bool,
}

struct AutoAdventureCoin {
    state: Mutex<State>,
    runtime: Runtime,
    owner: Owner,
    settings: Arc<Settings>,
    cached_threshold: AtomicU32,
    last_settings_rev: AtomicU64,
    last_credits_raw: AtomicU32,
    model: Arc<Model>,
    clock: Millis,
    chat: Arc<Chat>,
    prefix: String,
}

impl AutoAdventureCoin {
    #[inline]
    fn threshold(&self) -> u32 {
        self.cached_threshold.load(Ordering::Acquire)
    }

    fn sync_threshold(&self) -> bool {
        let rev = self.settings.revision();
        if self.last_settings_rev.swap(rev, Ordering::AcqRel) == rev {
            return false;
        }
        let next = self
            .settings
            .data_shared()
            .get("threshold")
            .and_then(parse_threshold_value)
            .unwrap_or(DEFAULT_THRESHOLD);
        self.cached_threshold.store(next, Ordering::Release);
        true
    }

    fn reset_on_login(&self) {
        let timer = {
            let mut state = self.state.lock().unwrap();
            state.last_credits = None;
            state.last_credits_at = 0;
            state.last_used_credit_value = None;
            state.last_use_at = None;
            state.pending_use = false;
            state.player_loc = None;
            state.player_w = 0.0;
            state.retry_timer.take()
        };
        self.last_credits_raw.store(NO_CREDITS, Ordering::Release);
        if let Some(id) = timer {
            self.runtime.clone().cancel_timer(id);
        }
    }

    fn close(&self) {
        let timer = {
            let mut state = self.state.lock().unwrap();
            state.destroyed = true;
            state.retry_timer.take()
        };
        if let Some(id) = timer {
            self.runtime.clone().cancel_timer(id);
        }
    }

    fn schedule_retry(self: &Arc<Self>, delay_ms: u64) -> Result<()> {
        let old = self.state.lock().unwrap().retry_timer.take();
        if let Some(id) = old {
            self.runtime.clone().cancel_timer(id);
        }
        let weak = Arc::downgrade(self);
        let id = self.runtime.clone().timer(
            &self.owner,
            delay_ms.max(1),
            None,
            move |_, dispatch, _| {
                if let Some(this) = weak.upgrade() {
                    {
                        let mut state = this.state.lock().unwrap();
                        state.retry_timer = None;
                        state.pending_use = false;
                        if state.destroyed {
                            return Ok(());
                        }
                    }
                    this.maybe_use_coin_item(dispatch)?;
                }
                Ok(())
            },
        )?;
        let mut state = self.state.lock().unwrap();
        if state.destroyed {
            drop(state);
            self.runtime.clone().cancel_timer(id);
            return Ok(());
        }
        let replaced = state.retry_timer.replace(id);
        drop(state);
        if let Some(prev) = replaced {
            self.runtime.clone().cancel_timer(prev);
        }
        Ok(())
    }

    fn update_credits(self: &Arc<Self>, dispatch: &mut Dispatch, credits: u32) -> Result<()> {
        if credits > MAX_CREDITS {
            return Ok(());
        }
        let now = (self.clock)();
        {
            let mut state = self.state.lock().unwrap();
            if state.destroyed {
                return Ok(());
            }
            state.last_credits = Some(credits);
            state.last_credits_at = now;
            if state.last_used_credit_value != Some(credits) {
                state.last_used_credit_value = None;
            }
        }
        self.last_credits_raw.store(credits, Ordering::Release);
        if credits < self.threshold() {
            self.maybe_use_coin_item(dispatch)?;
        }
        Ok(())
    }

    fn update_location(self: &Arc<Self>, dispatch: &mut Dispatch, loc: Vec3, w: f64) -> Result<()> {
        {
            let mut state = self.state.lock().unwrap();
            if state.destroyed {
                return Ok(());
            }
            state.player_loc = Some(loc);
            state.player_w = w;
        }
        // Fast atomic exit: skip clock/inventory checks whenever coins are unknown or >= threshold.
        if self.last_credits_raw.load(Ordering::Acquire) < self.threshold() {
            self.maybe_use_coin_item(dispatch)?;
        }
        Ok(())
    }

    fn find_coin_item(&self) -> Result<Option<(u32, u64)>> {
        for id in COIN_ITEM_IDS {
            if let Some(item) = self.model.inventory.find(Container::BagOrPockets, &[id])? {
                let item = item.lock().unwrap();
                let item_id = item.fields["id"].as_u64().unwrap_or(id) as u32;
                let dbid = item.fields["dbid"].as_u64().unwrap_or(0);
                return Ok(Some((item_id, dbid)));
            }
        }
        Ok(None)
    }

    fn maybe_use_coin_item(self: &Arc<Self>, dispatch: &mut Dispatch) -> Result<()> {
        let threshold = self.threshold();
        if self.last_credits_raw.load(Ordering::Acquire) >= threshold {
            return Ok(());
        }
        let now = (self.clock)();
        let cooldown_left = {
            let state = self.state.lock().unwrap();
            if state.destroyed {
                return Ok(());
            }
            let Some(credits) = state.last_credits else {
                return Ok(());
            };
            if credits >= threshold {
                return Ok(());
            }
            if now.saturating_sub(state.last_credits_at) > CREDIT_FRESH_MS {
                return Ok(());
            }
            if state.last_used_credit_value == Some(credits) || state.pending_use {
                return Ok(());
            }
            let left = state
                .last_use_at
                .map_or(0, |last| USE_COOLDOWN_MS.saturating_sub(now.saturating_sub(last)));
            if left == 0 && state.player_loc.is_none() {
                return Ok(());
            }
            left
        };
        if cooldown_left > 0 {
            return self.schedule_retry(cooldown_left);
        }

        let Some((item_id, item_dbid)) = self.find_coin_item()? else {
            return Ok(());
        };

        let (loc, w) = {
            let mut state = self.state.lock().unwrap();
            if state.destroyed || state.pending_use {
                return Ok(());
            }
            let Some(credits) = state.last_credits else {
                return Ok(());
            };
            if credits >= threshold
                || now.saturating_sub(state.last_credits_at) > CREDIT_FRESH_MS
                || state.last_used_credit_value == Some(credits)
            {
                return Ok(());
            }
            let Some(loc) = state.player_loc else {
                return Ok(());
            };
            state.pending_use = true;
            state.last_use_at = Some(now);
            state.last_used_credit_value = Some(credits);
            (loc, state.player_w)
        };

        let game_id = self.model.me.snapshot()["gameId"].as_u64().unwrap_or(0);
        let fields = BTreeMap::from([
            (Name::from("gameId"), FieldValue::UInt64(game_id)),
            (Name::from("id"), FieldValue::Int32(item_id as i32)),
            (Name::from("dbid"), FieldValue::UInt64(item_dbid)),
            (Name::from("target"), FieldValue::UInt64(0)),
            (Name::from("amount"), FieldValue::Int32(1)),
            (Name::from("dest"), FieldValue::Vec3(Vec3::new(0.0, 0.0, 0.0))),
            (Name::from("loc"), FieldValue::Vec3(loc)),
            (Name::from("w"), FieldValue::Angle(w)),
            (Name::from("unk1"), FieldValue::UInt32(0)),
            (Name::from("unk2"), FieldValue::UInt32(0)),
            (Name::from("unk3"), FieldValue::UInt32(0)),
            (Name::from("unk4"), FieldValue::Bool(true)),
        ]);
        let send_result = dispatch.write_message(true, "C_USE_ITEM", Some(3), &fields);
        self.schedule_retry(USE_COOLDOWN_MS)?;
        send_result.context("Could not send C_USE_ITEM")?;
        Ok(())
    }

    fn command(self: &Arc<Self>, dispatch: &mut Dispatch, args: &[String]) -> Result<()> {
        let threshold = args
            .first()
            .filter(|arg| !arg.trim().is_empty())
            .and_then(|arg| parse_threshold_str(arg));
        let Some(threshold) = threshold else {
            self.chat.message(
                dispatch,
                Some(&self.prefix),
                r##"<font color="#ffcc00">用法: /8 aacoin 500（可设置 1-2400）</font>"##,
            )?;
            return Ok(());
        };
        self.settings.change("threshold", json!(threshold), true)?;
        self.cached_threshold.store(threshold, Ordering::Release);
        self.last_settings_rev
            .store(self.settings.revision(), Ordering::Release);
        self.chat.message(
            dispatch,
            Some(&self.prefix),
            &format!(r##"<font color="#00ff00">设定为:{threshold}</font>"##),
        )?;
        self.maybe_use_coin_item(dispatch)
    }
}

pub fn install(
    _root: &Path,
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
        .context("aacoin requires native game state")?;
    model.initialize(dispatch, "inventory")?;
    let settings = services.settings.get(ID)?;
    let initial_rev = settings.revision();
    let initial_threshold = settings
        .data_shared()
        .get("threshold")
        .and_then(parse_threshold_value)
        .unwrap_or(DEFAULT_THRESHOLD);

    let this = Arc::new(AutoAdventureCoin {
        state: Mutex::new(State::default()),
        runtime: runtime.clone(),
        owner: owner.clone(),
        settings: settings.clone(),
        cached_threshold: AtomicU32::new(initial_threshold),
        last_settings_rev: AtomicU64::new(initial_rev),
        last_credits_raw: AtomicU32::new(NO_CREDITS),
        model,
        clock,
        chat: chat.clone(),
        prefix: services.label(ID, "aacoin"),
    });

    // S_LOGIN resets all session state with zero packet parsing overhead.
    let weak = Arc::downgrade(&this);
    runtime.hook_event(owner, dispatch, "S_LOGIN", HookOptions::default(), move |_, _| {
        if let Some(this) = weak.upgrade() {
            this.reset_on_login();
        }
        None
    })?;

    // C_PLAYER_LOCATION v5: flat zero-allocation reads of loc and w.
    let loc_layout = dispatch.flat_layout("C_PLAYER_LOCATION", Some(5)).ok().flatten();
    let f_loc = loc_layout.as_ref().and_then(|l| l.field("loc"));
    let f_w = loc_layout.as_ref().and_then(|l| l.field("w"));
    let weak = Arc::downgrade(&this);
    runtime.hook_lazy_readonly(
        owner,
        dispatch,
        "C_PLAYER_LOCATION",
        5,
        HookOptions::default(),
        move |dispatch, view, _, _| {
            let Some(this) = weak.upgrade() else {
                return None;
            };
            let result = if let (Some(f_loc), Some(f_w), Some(reader)) = (f_loc, f_w, view.flat()) {
                match (reader.read_vec3(f_loc), reader.read_f64(f_w)) {
                    (Some(loc), Some(w)) => this.update_location(dispatch, loc, w),
                    _ => Ok(()),
                }
            } else {
                view.parsed(dispatch).and_then(|fields| {
                    let loc = match fields.get("loc") {
                        Some(FieldValue::Vec3(v) | FieldValue::Vec3fa(v)) => *v,
                        _ => return Ok(()),
                    };
                    let w = match fields.get("w") {
                        Some(FieldValue::Angle(v) | FieldValue::Double(v)) => *v,
                        _ => 0.0,
                    };
                    this.update_location(dispatch, loc, w)
                })
            };
            if let Err(error) = result {
                this.runtime.record_error(format!("aacoin: {error:#}"));
            }
            None
        },
    )?;

    let weak = Arc::downgrade(&this);
    runtime.on(owner, "game.inventory.update", false, move |_, dispatch, _| {
        if let Some(this) = weak.upgrade() {
            this.maybe_use_coin_item(dispatch)?;
        }
        Ok(())
    })?;

    // S_PLAYER_STAT_UPDATE v14: flat zero-allocation read of adventureCoins.
    let stat_layout = dispatch
        .flat_layout("S_PLAYER_STAT_UPDATE", Some(14))
        .ok()
        .flatten();
    let f_coins = stat_layout.as_ref().and_then(|l| l.field("adventureCoins"));
    let weak = Arc::downgrade(&this);
    runtime.hook_lazy_readonly(
        owner,
        dispatch,
        "S_PLAYER_STAT_UPDATE",
        14,
        HookOptions {
            order: -100_000.0,
            ..Default::default()
        },
        move |dispatch, view, _, _| {
            let Some(this) = weak.upgrade() else {
                return None;
            };
            let result = if let (Some(f_coins), Some(reader)) = (f_coins, view.flat()) {
                match reader.read_u32(f_coins) {
                    Some(coins) => this.update_credits(dispatch, coins),
                    None => Ok(()),
                }
            } else {
                view.parsed(dispatch).and_then(|fields| {
                    if let Some(coins) = fields
                        .get("adventureCoins")
                        .and_then(FieldValue::as_u64)
                        .and_then(|v| u32::try_from(v).ok())
                    {
                        this.update_credits(dispatch, coins)
                    } else {
                        Ok(())
                    }
                })
            };
            if let Err(error) = result {
                this.runtime.record_error(format!("aacoin: {error:#}"));
            }
            None
        },
    )?;

    // Fallback raw hook for servers that still send S_PLAYER_CHANGE_ACTPOINT.
    let weak = Arc::downgrade(&this);
    if let Err(error) = runtime.hook_raw(
        owner,
        dispatch,
        "S_PLAYER_CHANGE_ACTPOINT",
        HookOptions {
            order: -100_000.0,
            ..Default::default()
        },
        move |dispatch, _, data, _, _, _| {
            if data.len() >= 8 {
                let credits = u32::from_le_bytes([data[4], data[5], data[6], data[7]]);
                if let Some(this) = weak.upgrade() {
                    if let Err(error) = this.update_credits(dispatch, credits) {
                        this.runtime.record_error(format!("aacoin: {error:#}"));
                    }
                }
            }
            RawHookOutcome::Pass
        },
    ) {
        chat.log(&format!("Failed to hook S_PLAYER_CHANGE_ACTPOINT.raw: {error:#}"));
    }

    let weak = Arc::downgrade(&this);
    runtime.register_command(owner, &["aacoin"], move |_, dispatch, args| {
        if let Some(this) = weak.upgrade() {
            this.command(dispatch, args)?;
        }
        Ok(Value::Null)
    })?;

    let cleanup = this.clone();
    let polled = this.clone();
    let saved = this.clone();
    let restored = this;
    Ok(Port {
        owner: owner.clone(),
        settings: Some(settings),
        save: true,
        cleanup: Some(Arc::new(move || cleanup.close())),
        poll: Some(Arc::new(move |dispatch| {
            if polled.sync_threshold() {
                polled.maybe_use_coin_item(dispatch)?;
            }
            Ok(())
        })),
        save_state: Some(Arc::new(move || {
            let state = saved.state.lock().unwrap();
            json!({
                "last_credits": state.last_credits,
                "last_credits_at": state.last_credits_at,
                "last_used_credit_value": state.last_used_credit_value,
                "last_use_at": state.last_use_at,
                "player_loc": state.player_loc,
                "player_w": state.player_w,
            })
        })),
        restore_state: Some(Arc::new(move |value| {
            let mut state = restored.state.lock().unwrap();
            state.last_credits = value["last_credits"].as_u64().and_then(|v| u32::try_from(v).ok());
            state.last_credits_at = value["last_credits_at"].as_u64().unwrap_or(0);
            state.last_used_credit_value = value["last_used_credit_value"]
                .as_u64()
                .and_then(|v| u32::try_from(v).ok());
            state.last_use_at = value["last_use_at"].as_u64();
            state.player_loc = serde_json::from_value(value["player_loc"].clone()).ok();
            state.player_w = value["player_w"].as_f64().unwrap_or(0.0);
            restored
                .last_credits_raw
                .store(state.last_credits.unwrap_or(NO_CREDITS), Ordering::Release);
        })),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicU64;
    use toolbox_core::{PaddingTable, ProtocolCatalog};
    use toolbox_native::{
        chat::Chat as NativeChat,
        client_data::ClientData,
        game::GameState as NativeGameState,
        game_model::Model as NativeModel,
        plugins::host,
        ports::{Services as NativeServices, Shared},
        query::Broker,
        runtime::{Runtime as NativeRuntime, Scope},
        settings::Bank,
    };

    struct Harness {
        _root: tempfile::TempDir,
        runtime: NativeRuntime,
        dispatch: toolbox_core::Dispatch,
        _chat: Arc<NativeChat>,
        bank: Arc<Bank>,
        port: Port,
        now: Arc<AtomicU64>,
    }

    impl Harness {
        fn new(threshold: Option<u32>) -> Self {
            let root = tempfile::tempdir().unwrap();
            if let Some(t) = threshold {
                let dir = root.path().join("modules/aacoin");
                std::fs::create_dir_all(&dir).unwrap();
                std::fs::write(
                    dir.join("config.json"),
                    json!({"version": 1, "data": {"threshold": t}}).to_string(),
                )
                .unwrap();
            }
            let data_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../release/data");
            let catalog = Arc::new(ProtocolCatalog::load(&data_dir, "pc", 100).unwrap());
            let mut dispatch = toolbox_core::Dispatch::new(
                catalog,
                Arc::new(PaddingTable::default()),
                376012,
                100,
                2,
                "pc",
                false,
            );
            let mut runtime = NativeRuntime::default();
            let now = Arc::new(AtomicU64::new(1_000_000));
            let clock_ref = now.clone();
            let clock: Millis = Arc::new(move || clock_ref.load(Ordering::Acquire));
            runtime.set_clock(clock.clone());

            let bank = Bank::new(root.path());
            let cmd_settings = bank.get("command").unwrap();
            let chat = NativeChat::install(&mut runtime, &mut dispatch, cmd_settings, "eme", "live").unwrap();
            let gs_owner = runtime.load("tera-game-state", Scope::Network(1)).unwrap();
            let game = NativeGameState::install(
                &mut runtime,
                &gs_owner,
                &mut dispatch,
                Arc::new(std::time::Instant::now),
            )
            .unwrap();
            let broker = Broker::new(Arc::new(|_, _, _| Ok(())), clock.clone());
            let data = ClientData::start(1, 100, broker).unwrap();
            let model = NativeModel::install(data, &mut runtime, &gs_owner, &mut dispatch, clock.clone()).unwrap();

            let owner = runtime.load(ID, Scope::Network(1)).unwrap();
            let native_services = NativeServices {
                shared: Arc::new(Shared::default()),
                wake: Default::default(),
                ping: Default::default(),
                tcp_stats: Default::default(),
                library: Default::default(),
                publisher: "eme".into(),
                game,
                model: Some(model),
                client: None,
                settings: bank.clone(),
                random: Arc::new(|| 0.0),
                labels: Default::default(),
                reloadable: Default::default(),
                lancer_blocks_predicted: Default::default(),
                ping_cache: Default::default(),
            };
            let offered = host::services(ID, &native_services);
            let mut plugin_runtime = host::runtime(&runtime);
            let port = install(
                root.path(),
                &mut plugin_runtime,
                &owner,
                &mut dispatch,
                chat.clone(),
                clock,
                &offered,
            )
            .unwrap();

            // Log in and spawn so chat messages emit immediately.
            let mut h = Self {
                _root: root,
                runtime,
                dispatch,
                _chat: chat,
                bank,
                port,
                now,
            };
            h.send_packet("S_LOGIN", 14, json!({"gameId": 77u64, "templateId": 10105}));
            h.send_packet("S_SPAWN_ME", 3, json!({"gameId": 77u64, "loc": {"x": 10.0, "y": 20.0, "z": 30.0}, "w": 0.5, "alive": true}));
            h.advance(2_100);
            h.dispatch.emitted_packets.clear();
            h
        }

        fn send_packet(&mut self, name: &str, version: u32, data: Value) {
            let fields = toolbox_plugin::host::packet::event(&mut self.dispatch, name, version, &data).unwrap();
            let bytes = self.dispatch.write_packet_bytes(name, Some(version), &fields).unwrap();
            self.dispatch.handle(bytes, name.starts_with("S_"), false).unwrap();
            let now = self.now.load(Ordering::Acquire);
            self.runtime.advance(&mut self.dispatch, now).unwrap();
        }

        fn send_inventory(&mut self, items: &[(u32, u64)]) {
            let list: Vec<Value> = items
                .iter()
                .enumerate()
                .map(|(slot, (id, dbid))| json!({"id": id, "dbid": dbid, "slot": slot as u32, "amount": 5}))
                .collect();
            self.send_packet(
                "S_ITEMLIST",
                4,
                json!({
                    "gameId": 77u64,
                    "container": 0,
                    "pocket": 0,
                    "numPockets": 1,
                    "size": 40,
                    "first": true,
                    "more": false,
                    "lastInBatch": true,
                    "items": list,
                }),
            );
        }

        fn send_raw_actpoint(&mut self, payload: &[u8]) {
            let code = self.dispatch.opcode_for_name("S_PLAYER_CHANGE_ACTPOINT").unwrap();
            let mut buf = Vec::with_capacity(4 + payload.len());
            buf.extend_from_slice(&((4 + payload.len()) as u16).to_le_bytes());
            buf.extend_from_slice(&code.to_le_bytes());
            buf.extend_from_slice(payload);
            self.dispatch.handle(buf, true, false).unwrap();
            let now = self.now.load(Ordering::Acquire);
            self.runtime.advance(&mut self.dispatch, now).unwrap();
        }

        fn advance(&mut self, ms: u64) {
            let now = self.now.fetch_add(ms, Ordering::AcqRel) + ms;
            self.runtime.advance(&mut self.dispatch, now).unwrap();
        }

        fn used_items(&mut self) -> Vec<(i32, u64, Vec3)> {
            let code = self.dispatch.opcode_for_name("C_USE_ITEM").unwrap();
            let raw: Vec<Vec<u8>> = self
                .dispatch
                .emitted_packets
                .iter()
                .filter(|p| p.opcode == code)
                .map(|p| p.data.clone())
                .collect();
            raw.into_iter()
                .map(|bytes| {
                    let pkt = self.dispatch.parse_packet("C_USE_ITEM", Some(3), &bytes).unwrap();
                    let id = match pkt.get("id") {
                        Some(FieldValue::Int32(v)) => *v,
                        _ => 0,
                    };
                    let dbid = pkt.get("dbid").and_then(FieldValue::as_u64).unwrap_or(0);
                    let loc = match pkt.get("loc") {
                        Some(FieldValue::Vec3(v)) => *v,
                        _ => Vec3::new(0.0, 0.0, 0.0),
                    };
                    (id, dbid, loc)
                })
                .collect()
        }

        fn chat_messages(&mut self) -> Vec<String> {
            let code = self.dispatch.opcode_for_name("S_PRIVATE_CHAT").unwrap();
            let raw: Vec<Vec<u8>> = self
                .dispatch
                .emitted_packets
                .iter()
                .filter(|p| p.opcode == code)
                .map(|p| p.data.clone())
                .collect();
            raw.into_iter()
                .map(|bytes| {
                    let pkt = self.dispatch.parse_packet("S_PRIVATE_CHAT", Some(1), &bytes).unwrap();
                    match pkt.get("message") {
                        Some(FieldValue::String(s)) => s.clone(),
                        _ => String::new(),
                    }
                })
                .collect()
        }
    }

    impl Drop for Harness {
        fn drop(&mut self) {
            if let Some(cleanup) = &self.port.cleanup {
                cleanup();
            }
        }
    }

    #[test]
    fn uses_priority_coin_item_on_stat_update_and_respects_cooldown_and_dedup() {
        let mut h = Harness::new(Some(600));
        // Provide lower priority item first, then higher priority item.
        h.send_inventory(&[(160867, 1001), (205118, 1002)]);
        h.send_packet("C_PLAYER_LOCATION", 5, json!({"loc": {"x": 100.0, "y": 200.0, "z": 300.0}, "w": 1.25}));

        // Above threshold -> does nothing.
        h.send_packet("S_PLAYER_STAT_UPDATE", 14, json!({"adventureCoins": 600}));
        assert!(h.used_items().is_empty());

        // Below threshold -> picks 205118 over 160867.
        h.send_packet("S_PLAYER_STAT_UPDATE", 14, json!({"adventureCoins": 400}));
        let used = h.used_items();
        assert_eq!(used.len(), 1);
        assert_eq!((used[0].0, used[0].1), (205118, 1002));
        assert_eq!(used[0].2, Vec3::new(100.0, 200.0, 300.0));

        // Same credit value during/after cooldown is suppressed until credits change.
        h.advance(16_000);
        h.send_packet("S_PLAYER_STAT_UPDATE", 14, json!({"adventureCoins": 400}));
        assert_eq!(h.used_items().len(), 1);

        // Credit changes to a different value below threshold -> fires again.
        h.send_packet("S_PLAYER_STAT_UPDATE", 14, json!({"adventureCoins": 399}));
        assert_eq!(h.used_items().len(), 2);

        // Another credit change within 15s cooldown -> deferred until cooldown expires.
        h.advance(5_000);
        h.send_packet("S_PLAYER_STAT_UPDATE", 14, json!({"adventureCoins": 350}));
        assert_eq!(h.used_items().len(), 2);
        h.advance(9_999);
        assert_eq!(h.used_items().len(), 2);
        h.advance(1);
        assert_eq!(h.used_items().len(), 3);
    }

    #[test]
    fn raw_actpoint_fallback_freshness_and_deferred_location() {
        let mut h = Harness::new(Some(500));
        h.send_inventory(&[(205117, 2001)]);

        // Truncated or out-of-range raw packet ignored.
        h.send_raw_actpoint(&[1, 2]);
        h.send_raw_actpoint(&100_001u32.to_le_bytes());

        // Credits arrive before location -> waits until C_PLAYER_LOCATION arrives.
        h.send_raw_actpoint(&250u32.to_le_bytes());
        assert!(h.used_items().is_empty());

        // Still fresh (< 30s): C_PLAYER_LOCATION triggers use.
        h.advance(10_000);
        h.send_packet("C_PLAYER_LOCATION", 5, json!({"loc": {"x": 1.0, "y": 2.0, "z": 3.0}, "w": 0.0}));
        assert_eq!(h.used_items().len(), 1);

        // Stale credits (> 30s) do not trigger after S_LOGIN + new stale reading.
        h.send_packet("S_LOGIN", 14, json!({"gameId": 77u64, "templateId": 10105}));
        h.send_raw_actpoint(&100u32.to_le_bytes());
        h.advance(31_000);
        h.send_packet("C_PLAYER_LOCATION", 5, json!({"loc": {"x": 1.0, "y": 2.0, "z": 3.0}, "w": 0.0}));
        assert_eq!(h.used_items().len(), 1);
    }

    #[test]
    fn command_validates_persists_and_triggers_immediately() {
        let mut h = Harness::new(Some(500));
        h.send_inventory(&[(205119, 3001)]);
        h.send_packet("C_PLAYER_LOCATION", 5, json!({"loc": {"x": 5.0, "y": 6.0, "z": 7.0}, "w": 0.0}));
        h.send_packet("S_PLAYER_STAT_UPDATE", 14, json!({"adventureCoins": 800}));
        assert!(h.used_items().is_empty());

        // Invalid values show usage.
        for bad in [&["aacoin"][..], &["aacoin", "0"], &["aacoin", "2401"], &["aacoin", "12.5"], &["aacoin", "abc"]] {
            let args: Vec<String> = bad.iter().map(|s| (*s).into()).collect();
            h.runtime.execute(&mut h.dispatch, &args).unwrap();
        }
        assert!(h.chat_messages().iter().all(|m| m.contains("用法: /8 aacoin 500")));
        h.dispatch.emitted_packets.clear();

        // Raising threshold above current 800 coins triggers coin consumption immediately.
        h.runtime
            .execute(&mut h.dispatch, &["aacoin".into(), "1000".into()])
            .unwrap();
        assert_eq!(h.bank.get(ID).unwrap().data()["threshold"], json!(1000));
        assert!(h.chat_messages().iter().any(|m| m.contains("设定为:1000")));
        assert_eq!(h.used_items().len(), 1);
    }

    #[test]
    fn settings_migration_matches_js_migrator() {
        assert_eq!(crate::migrate_settings(json!({})), json!({"threshold": 500}));
        assert_eq!(crate::migrate_settings(json!({"threshold": 0})), json!({"threshold": 500}));
        assert_eq!(crate::migrate_settings(json!({"threshold": 2401})), json!({"threshold": 500}));
        assert_eq!(crate::migrate_settings(json!({"threshold": 600.5})), json!({"threshold": 500}));
        assert_eq!(crate::migrate_settings(json!({"threshold": 600, "extra": true})), json!({"threshold": 600, "extra": true}));
    }
}
