//! Ping's shared latency/jitter API, packet fallback and native TCP sampler.
use crate::{
    chat::Chat,
    library_state::Library,
    ports::{Millis, Port, Services},
    runtime::{Owner, Runtime},
};
use anyhow::{Context, Result};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc, Mutex,
    },
};
use toolbox_core::{
    Dispatch, FieldValue, HookFilter, HookOptions, RawHookOutcome as R,
};
struct State {
    samples: Vec<f64>,
    ping: f64,
    jitter: f64,
    faked: HashMap<(&'static str, u32), u64>,
    skill_cache: Option<u32>,
    old: bool,
    timer: Option<u64>,
    started: u64,
}
pub struct Ping {
    state: Mutex<State>,
    ping_bits: AtomicU64,
    jitter_bits: AtomicU64,
    max_ping_cache_size_bits: AtomicU64,
    max_accepted_jitter_bits: AtomicU64,
    fake_ping: AtomicBool,
    using_vpn: AtomicBool,
    tcp_timer: Mutex<Option<u64>>,
    sampler: Arc<Mutex<crate::tcp_stats::Sampler>>,
    config_path: PathBuf,
    clock: Millis,
    library: Arc<Library>,
    runtime: Runtime,
    owner: Owner,
}
#[test]
fn game_ping_defaults_on_but_respects_opt_out() {
    assert!(use_game_ping(&json!({})));
    assert!(!use_game_ping(&json!({"usingVPN": false})));
    for raw in [
        include_str!("../../release/modules/ping/config.json"),
        include_str!("../../release/modules/ping-remover-legacy/config.json"),
    ] {
        assert_eq!(serde_json::from_str::<Value>(raw).unwrap()["usingVPN"], true);
    }
}
fn use_game_ping(config: &Value) -> bool {
    config.get("usingVPN").is_none_or(crate::settings::truthy)
}
impl Ping {
    #[cfg(test)]
    pub fn prediction_fixture(
        library: Arc<Library>,
        runtime: Runtime,
        owner: Owner,
        clock: Millis,
        ping: f64,
        jitter: f64,
    ) -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::new(State {
                samples: vec![ping],
                ping,
                jitter,
                faked: HashMap::new(),
                skill_cache: None,
                old: false,
                timer: None,
                started: 0,
            }),
            ping_bits: AtomicU64::new(ping.to_bits()),
            jitter_bits: AtomicU64::new(jitter.to_bits()),
            max_ping_cache_size_bits: AtomicU64::new(30.0f64.to_bits()),
            max_accepted_jitter_bits: AtomicU64::new(f64::NAN.to_bits()),
            fake_ping: AtomicBool::new(true),
            using_vpn: AtomicBool::new(false),
            tcp_timer: Mutex::new(None),
            sampler: Arc::new(Mutex::new(crate::tcp_stats::Sampler::default())),
            config_path: PathBuf::new(),
            clock,
            library,
            runtime,
            owner,
        })
    }
    #[cfg(test)]
    pub fn set_values(&self, ping: f64, jitter: f64) {
        let mut state = self.state.lock().unwrap();
        state.samples = vec![ping];
        state.ping = ping;
        state.jitter = jitter;
        self.ping_bits.store(ping.to_bits(), Ordering::Release);
        self.jitter_bits.store(jitter.to_bits(), Ordering::Release);
    }
    #[inline]
    pub fn values(&self) -> (f64, f64) {
        (
            f64::from_bits(self.ping_bits.load(Ordering::Acquire)),
            f64::from_bits(self.jitter_bits.load(Ordering::Acquire)),
        )
    }
    pub fn samples(&self) -> Vec<f64> {
        self.state.lock().unwrap().samples.clone()
    }
    pub fn add_result(&self, ping: f64) {
        let max_size = f64::from_bits(self.max_ping_cache_size_bits.load(Ordering::Acquire));
        let mut state = self.state.lock().unwrap();
        state.samples.push(ping);
        if state.samples.len() as f64 >= max_size {
            state.samples.remove(0);
        }
        state.ping = state.samples.iter().copied().fold(f64::INFINITY, minimum);
        self.ping_bits.store(state.ping.to_bits(), Ordering::Release);
    }
    pub fn listener_response(&self, data: &str) {
        let mut values = data.split(',');
        let current = crate::js_number::number_string(values.next().unwrap_or(""));
        let min = values
            .next()
            .map(crate::js_number::number_string)
            .unwrap_or(f64::NAN);
        if min <= 0.0 || current >= 50000.0 {
            return;
        }
        self.add_result(current);
    }
    fn cancel(&self) {
        let timer = self.state.lock().unwrap().timer.take();
        if let Some(timer) = timer {
            self.runtime.clone().cancel_timer(timer);
        }
    }
    fn cancel_tcp(&self) {
        let timer = self.tcp_timer.lock().unwrap().take();
        if let Some(timer) = timer {
            self.runtime.clone().cancel_timer(timer);
        }
    }
    fn start_tcp(self: &Arc<Self>, delay_ms: u64) -> Result<()> {
        self.cancel_tcp();
        let state = self.clone();
        let sampler = self.sampler.clone();
        let id = self.runtime.clone().timer(&self.owner, delay_ms, Some(delay_ms), move |_, _, _| {
            if state.using_vpn.load(Ordering::Acquire) {
                return Ok(());
            }
            if let Ok(Some((current, min))) = sampler.lock().unwrap().sample() {
                state.listener_response(&format!("{current},{min},0"));
            }
            Ok(())
        })?;
        *self.tcp_timer.lock().unwrap() = Some(id);
        Ok(())
    }
    pub(crate) fn apply_config(self: &Arc<Self>, dispatch: &mut Dispatch, config: &Value) -> Result<()> {
        let max_size = crate::js_number::number(&config["maxPingCacheSize"]);
        let max_jitter = crate::js_number::number(&config["maxAcceptedJitter"]);
        let fake_ping = config["fakePing"] != false;
        let using_vpn = use_game_ping(&config);
        let renew_delay = crate::js_number::timeout(crate::js_number::number(&config["pingRenewTimer"]));

        self.max_ping_cache_size_bits.store(max_size.to_bits(), Ordering::Release);
        self.max_accepted_jitter_bits.store(max_jitter.to_bits(), Ordering::Release);
        self.fake_ping.store(fake_ping, Ordering::Release);
        self.using_vpn.store(using_vpn, Ordering::Release);

        {
            let mut state = self.state.lock().unwrap();
            if max_size.is_finite() && max_size > 1.0 {
                let keep = (max_size as usize).saturating_sub(1).max(1);
                if state.samples.len() > keep {
                    let drop_count = state.samples.len() - keep;
                    state.samples.drain(0..drop_count);
                    state.ping = state.samples.iter().copied().fold(f64::INFINITY, minimum);
                    self.ping_bits.store(state.ping.to_bits(), Ordering::Release);
                }
            }
        }
        if using_vpn {
            self.cancel_tcp();
            self.old(dispatch, false)?;
            if self.state.lock().unwrap().timer.is_none() {
                self.start()?;
            }
        } else {
            self.cancel();
            self.start_tcp(renew_delay)?;
        }
        Ok(())
    }
    fn start(self: &Arc<Self>) -> Result<()> {
        let state = self.clone();
        let id = self
            .runtime
            .clone()
            .timer(&self.owner, 6000, None, move |_, dispatch, _| {
                state.request(dispatch)
            })?;
        self.state.lock().unwrap().timer = Some(id);
        Ok(())
    }
    fn request(self: &Arc<Self>, dispatch: &mut Dispatch) -> Result<()> {
        self.cancel();
        crate::packet::send(dispatch, "C_REQUEST_GAMESTAT_PING", 1, json!({}))?;
        Ok(())
    }
    fn old(self: &Arc<Self>, dispatch: &mut Dispatch, force: bool) -> Result<()> {
        if self.state.lock().unwrap().old {
            return Ok(());
        }
        self.state.lock().unwrap().old = true;
        let state = self.clone();
        self.runtime.clone().hook_raw(
            &self.owner,
            dispatch,
            "S_SPAWN_ME",
            HookOptions::default(),
            move |_, _, _, _, _, _| {
                if !state.using_vpn.load(Ordering::Acquire) {
                    return R::Pass;
                }
                state.cancel();
                if let Err(error) = state.start() {
                    state.runtime.record_error(format!("{error:#}"));
                }
                R::Pass
            },
        )?;
        for name in ["S_LOAD_TOPO", "S_RETURN_TO_LOBBY"] {
            let state = self.clone();
            self.runtime.clone().hook_raw(
                &self.owner,
                dispatch,
                name,
                HookOptions::default(),
                move |_, _, _, _, _, _| {
                    state.cancel();
                    R::Pass
                },
            )?;
        }
        let state = self.clone();
        self.runtime.clone().hook_raw(
            &self.owner,
            dispatch,
            "C_REQUEST_GAMESTAT_PING",
            HookOptions {
                order: 100.0,
                filter: HookFilter {
                    fake: None,
                    ..Default::default()
                },
                once: false,
            },
            move |_, _, _, _, fake, _| {
                if !state.using_vpn.load(Ordering::Acquire) {
                    return R::Pass;
                }
                if !fake {
                    let delay = crate::js_number::timeout(state.values().0);
                    let _ = state.runtime.clone().timer(
                        &state.owner,
                        delay,
                        None,
                        move |_, dispatch, _| {
                            crate::packet::send(
                                dispatch,
                                "S_RESPONSE_GAMESTAT_PONG",
                                1,
                                json!({}),
                            )?;
                            Ok(())
                        },
                    );
                    R::Silenced
                } else {
                    state.state.lock().unwrap().started = (state.clock)();
                    R::Pass
                }
            },
        )?;
        let state = self.clone();
        self.runtime.clone().hook_raw(
            &self.owner,
            dispatch,
            "S_RESPONSE_GAMESTAT_PONG",
            HookOptions {
                order: 100.0,
                filter: HookFilter {
                    silenced: None,
                    ..Default::default()
                },
                once: false,
            },
            move |_, _, _, _, _, _| {
                if !state.using_vpn.load(Ordering::Acquire) {
                    return R::Pass;
                }
                let started = state.state.lock().unwrap().started;
                state.add_result((state.clock)() as f64 - started as f64);
                state.cancel();
                if let Err(error) = state.start() {
                    state.runtime.record_error(format!("{error:#}"));
                }
                R::Silenced
            },
        )?;
        if force {
            self.request(dispatch)?;
        }
        Ok(())
    }
    fn action_ids(
        self: &Arc<Self>,
        key: &'static str,
        dispatch: &mut Dispatch,
        who: u64,
        stage_nonzero: bool,
        mut skill_id: u32,
        fake: bool,
    ) -> Result<()> {
        if !self.library.is_me(who) || (key == "stage" && stage_nonzero) {
            return Ok(());
        }
        if self.library.job() == 9 {
            let template = self.library.template_id();
            if fake && skill_id / 10000 == 21 {
                self.state.lock().unwrap().skill_cache = Some(skill_id);
            } else {
                let cached = self.state.lock().unwrap().skill_cache;
                if i64::from(skill_id) - i64::from(template) * 100 == 8 {
                    if let Some(cached) = cached.filter(|value| *value != 0) {
                        skill_id = cached;
                    }
                }
            }
        }
        if fake {
            self.state
                .lock()
                .unwrap()
                .faked
                .insert((key, skill_id), (self.clock)());
            return Ok(());
        }
        if self.values().0 == 0.0 {
            self.old(dispatch, true)?;
        }
        let mut state = self.state.lock().unwrap();
        let result = state
            .faked
            .get(&(key, skill_id))
            .map(|time| (self.clock)() as f64 - *time as f64 - state.ping)
            .unwrap_or(f64::NAN);
        let max_jitter = f64::from_bits(self.max_accepted_jitter_bits.load(Ordering::Acquire));
        if result >= 0.0 && result <= max_jitter {
            state.jitter = result;
            self.jitter_bits
                .store(state.jitter.to_bits(), Ordering::Release);
        }
        Ok(())
    }
}
fn minimum(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else {
        a.min(b)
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
    let config_path = root.join("modules/ping/config.json");
    let config: Value = serde_json::from_slice(&std::fs::read(&config_path)?)?;
    let library = services
        .library
        .lock()
        .unwrap()
        .clone()
        .context("Ping requires native Library")?;
    let max_ping_cache_size = crate::js_number::number(&config["maxPingCacheSize"]);
    let max_accepted_jitter = crate::js_number::number(&config["maxAcceptedJitter"]);
    let fake_ping = config["fakePing"] != false;
    let using_vpn = use_game_ping(&config);
    let ping = Arc::new(Ping {
        state: Mutex::new(State {
            samples: vec![],
            ping: 0.0,
            jitter: 0.0,
            faked: HashMap::new(),
            skill_cache: None,
            old: false,
            timer: None,
            started: 0,
        }),
        ping_bits: AtomicU64::new(0.0f64.to_bits()),
        jitter_bits: AtomicU64::new(0.0f64.to_bits()),
        max_ping_cache_size_bits: AtomicU64::new(max_ping_cache_size.to_bits()),
        max_accepted_jitter_bits: AtomicU64::new(max_accepted_jitter.to_bits()),
        fake_ping: AtomicBool::new(fake_ping),
        using_vpn: AtomicBool::new(using_vpn),
        tcp_timer: Mutex::new(None),
        sampler: services.tcp_stats.clone(),
        config_path,
        clock,
        library,
        runtime: runtime.clone(),
        owner: owner.clone(),
    });
    for (name, version, key) in [("S_ACTION_STAGE", 9, "stage"), ("S_ACTION_END", 5, "end")] {
        let state = ping.clone();
        let layout = dispatch.flat_layout(name, Some(version))?;
        let gid_f = layout.as_ref().and_then(|l| l.field("gameId"));
        let stage_f = layout.as_ref().and_then(|l| l.field("stage"));
        let skill_f = layout.as_ref().and_then(|l| l.field("skill"));
        runtime.hook_lazy_readonly(
            owner,
            dispatch,
            name,
            version,
            HookOptions {
                order: 500.0,
                filter: HookFilter {
                    fake: None,
                    silenced: None,
                    ..Default::default()
                },
                once: false,
            },
            move |dispatch, view, fake, _| {
                let parsed_vals = if let (Some(gf), Some(sf), Some(r)) = (gid_f, skill_f, view.flat())
                {
                    let who = r.read_u64(gf).unwrap_or(0);
                    let stage_nonzero = stage_f
                        .and_then(|f| r.read_u64(f))
                        .is_some_and(|v| v != 0);
                    r.read_skill(sf).map(|s| (who, stage_nonzero, s.id))
                } else {
                    match view.parsed(dispatch) {
                        Ok(event) => {
                            let who = event
                                .get("gameId")
                                .and_then(FieldValue::as_u64)
                                .unwrap_or(0);
                            let stage_nonzero = event
                                .get("stage")
                                .and_then(FieldValue::as_u64)
                                .is_some_and(|v| v != 0);
                            match event.get("skill") {
                                Some(FieldValue::SkillId(s)) => Some((who, stage_nonzero, s.id)),
                                _ => None,
                            }
                        }
                        Err(error) => {
                            state.runtime.record_error(format!("Ping {key}: {error:#}"));
                            None
                        }
                    }
                };
                if let Some((who, stage_nonzero, skill_id)) = parsed_vals {
                    if let Err(error) = state.action_ids(key, dispatch, who, stage_nonzero, skill_id, fake)
                    {
                        state.runtime.record_error(format!("Ping {key}: {error:#}"));
                    }
                }
                None
            },
        )?;
    }
    let prefix = services
        .labels
        .get("ping")
        .filter(|s| !s.is_empty())
        .cloned()
        .unwrap_or_else(|| "ping".into());
    let state = ping.clone();
    runtime.register_command(owner, &["ping"], move |_, dispatch, args| {
        let samples = state.samples();
        if args.first().is_some_and(|arg| arg == "x") {
            for sample in &samples {
                chat.message(
                    dispatch,
                    Some(&prefix),
                    &format!("Fuck you taka: {}", crate::js_number::display(*sample)),
                )?;
            }
        }
        let max = samples.iter().copied().fold(f64::NEG_INFINITY, |a, b| {
            if a.is_nan() || b.is_nan() {
                f64::NAN
            } else {
                a.max(b)
            }
        });
        let min = samples.iter().copied().fold(f64::INFINITY, minimum);
        let avg = (samples.iter().sum::<f64>() / samples.len() as f64).floor();
        let (ping, jitter) = state.values();
        let display = crate::js_number::display;
        chat.message(
            dispatch,
            Some(&prefix),
            &format!(
                "Ping: min={} avg={} max={} variance={} jitter={}",
                display(ping),
                display(avg),
                display(max),
                display(max - min),
                display(jitter)
            ),
        )?;
        Ok(Value::Null)
    })?;
    let fake_gate = ping.clone();
    runtime.hook_raw(
        owner,
        dispatch,
        "C_REQUEST_GAMESTAT_PING",
        HookOptions {
            order: 75.0,
            ..Default::default()
        },
        move |dispatch, _, _, _, _, _| {
            if !fake_gate.fake_ping.load(Ordering::Acquire) {
                return R::Pass;
            }
            let _ = crate::packet::send(dispatch, "S_RESPONSE_GAMESTAT_PONG", 1, json!({}));
            R::Silenced
        },
    )?;
    if using_vpn {
        ping.old(dispatch, false)?;
    } else {
        let delay =
            crate::js_number::timeout(crate::js_number::number(&config["pingRenewTimer"]));
        ping.start_tcp(delay)?;
    }
    *services.ping.lock().unwrap() = Some(ping.clone());
    let shared = services.ping.clone();
    let polled = ping.clone();
    let bank = services.settings.clone();
    let last_rev = AtomicU64::new(bank.mod_config_revision("ping"));
    let saved = ping.clone();
    let restored = ping;
    let cleanup_ping = saved.clone();
    Ok(Port {
        owner: owner.clone(),
        settings: None,
        save: false,
        cleanup: Some(Arc::new(move || {
            cleanup_ping.cancel();
            cleanup_ping.cancel_tcp();
            *shared.lock().unwrap() = None;
        })),
        poll: Some(Arc::new(move |dispatch| {
            let rev = bank.mod_config_revision("ping");
            if last_rev.swap(rev, Ordering::AcqRel) != rev {
                let bytes = std::fs::read(&polled.config_path)?;
                let text = String::from_utf8_lossy(&bytes);
                let next: Value = serde_json::from_str(text.trim_start_matches('\u{feff}'))?;
                polled.apply_config(dispatch, &next)?;
            }
            Ok(())
        })),
        save_state: Some(Arc::new(move || {
            let state = saved.state.lock().unwrap();
            json!({
                "samples": state.samples,
                "ping": state.ping,
                "jitter": state.jitter,
            })
        })),
        restore_state: Some(Arc::new(move |value| {
            let mut state = restored.state.lock().unwrap();
            if let Some(arr) = value["samples"].as_array() {
                state.samples = arr.iter().filter_map(Value::as_f64).collect();
            }
            if let Some(p) = value["ping"].as_f64() {
                state.ping = p;
                restored.ping_bits.store(p.to_bits(), Ordering::Release);
            }
            if let Some(j) = value["jitter"].as_f64() {
                state.jitter = j;
                restored.jitter_bits.store(j.to_bits(), Ordering::Release);
            }
        })),
    })
}
