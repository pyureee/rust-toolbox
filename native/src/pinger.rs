use crate::{
    chat::Chat,
    packet,
    ports::{Millis, Port, Services},
    runtime::{Owner, Runtime},
};
use anyhow::Result;
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use toolbox_core::{Dispatch, HookOptions, ParsedHookOutcome, RawHookOutcome};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

const DISPLAY_TTL: Duration = Duration::from_secs(3);
/// How much of the connection `pinger report` covers.
const REPORT_MS: u64 = 5 * 60 * 1000;
/// Pings are slow on any connection while the game loads, so the ones during a loading screen and
/// this long after it are left out of the report.
const SETTLE_MS: u64 = 15_000;
/// A ping this far above the usual one is a spike.
const SPIKE_MS: u64 = 100;
/// Fewer pings than this say nothing yet.
const REPORT_PINGS: usize = 10;

static NEXT_DISPLAY_ID: AtomicU64 = AtomicU64::new(1);
static DISPLAY_SAMPLE: Mutex<Option<(u64, u64, Instant)>> = Mutex::new(None);

pub(crate) fn display_ping_ms() -> Option<u64> {
    let sample = *DISPLAY_SAMPLE.lock().ok()?;
    sample.and_then(|(_, value, at)| (Instant::now().saturating_duration_since(at) < DISPLAY_TTL).then_some(value))
}

/// How good a connection with this much jitter is, and the color for it. The ping doesn't matter: a
/// high but steady one plays fine.
fn rating(jitter: u64) -> (&'static str, &'static str) {
    match jitter {
        0..=5 => ("Excellent", "00FF00"),
        6..=10 => ("Very good", "CCFF33"),
        11..=15 => ("Good", "FFFF00"),
        _ => ("Bad", "FF0000"),
    }
}
/// The average ping, and the jitter: how much it changes from one ping to the next.
fn average_and_jitter(pings: &[u64]) -> (u64, u64) {
    let mean = |sum: u64, count: usize| (sum as f64 / count.max(1) as f64).round() as u64;
    let changes = pings.windows(2).map(|pair| pair[0].abs_diff(pair[1])).sum();
    (mean(pings.iter().sum(), pings.len()), mean(changes, pings.len().saturating_sub(1)))
}
/// Sums up `(time, ping)` samples in one chat line.
fn report(samples: &VecDeque<(u64, u64)>, now: u64) -> String {
    let recent: Vec<_> = samples.iter().filter(|(at, _)| now.saturating_sub(*at) <= REPORT_MS).collect();
    if recent.len() < REPORT_PINGS {
        return "Not enough pings measured yet. Try again in 30 seconds.".into();
    }
    let seconds = now.saturating_sub(recent[0].0).div_ceil(1000);
    let time = if seconds < 60 { format!("{seconds} sec") } else { format!("{} min", (seconds + 30) / 60) };
    let pings: Vec<_> = recent.iter().map(|(_, ping)| *ping).collect();
    let (average, jitter) = average_and_jitter(&pings);
    let (name, color) = rating(jitter);
    let (spikes, comment) = spikes(&pings, jitter);
    format!(
        "Last {time}: average ping {average} ms, average jitter <font color=\"#{color}\">{jitter} ms</font>, \
         {spikes}. Connection: <font color=\"#{color}\">{name}</font>{comment}"
    )
}
/// The spikes in one phrase, and a comment on what they do to the connection.
fn spikes(pings: &[u64], jitter: u64) -> (String, &'static str) {
    let mut sorted = pings.to_vec();
    sorted.sort_unstable();
    let limit = sorted[sorted.len() / 2] + SPIKE_MS;
    let worst = sorted[sorted.len() - 1];
    if worst < limit {
        return ("no ping spikes".into(), "");
    }
    // Slow pings in a row are one spike.
    let count = pings.chunk_by(|a, b| (*a < limit) == (*b < limit)).filter(|run| run[0] >= limit).count();
    let calm: Vec<_> = pings.iter().copied().filter(|&ping| ping < limit).collect();
    let comment = match (average_and_jitter(&calm).1, jitter) {
        (0..=10, 0..=10) => ". Smooth most of the time, until a spike hits.",
        (0..=10, _) => ". Steady in between, but spikes like that hold it back.",
        (11..=15, _) => ". Decent in between, but spikes like that drag it down.",
        _ => ". Shaky even when it isn't spiking.",
    };
    let plural = if count == 1 { "" } else { "s" };
    (format!("<font color=\"#FF0000\">{count} ping spike{plural} (worst {worst} ms)</font>"), comment)
}

struct State {
    enabled: bool,
    joined: bool,
    awaiting: bool,
    last: u64,
    timer: Option<u64>,
    destroyed: bool,
    /// When each ping came back and how long it took, for the report.
    samples: VecDeque<(u64, u64)>,
    /// Pings count for the report from this time on.
    settled_at: u64,
}
struct Pinger {
    display_id: u64,
    state: Mutex<State>,
    runtime: Runtime,
    owner: Owner,
    clock: Millis,
}
pub(crate) fn install(
    runtime: &mut Runtime,
    owner: &Owner,
    dispatch: &mut Dispatch,
    chat: Arc<Chat>,
    clock: Millis,
    services: &Services,
) -> Result<Port> {
    let settings = services.settings.get("pinger.js")?;
    let source = Arc::new(Pinger {
        display_id: NEXT_DISPLAY_ID.fetch_add(1, Ordering::Relaxed),
        state: Mutex::new(State {
            enabled: settings.enabled("enabled"),
            joined: false,
            awaiting: false,
            last: 0,
            timer: None,
            destroyed: false,
            samples: VecDeque::new(),
            settled_at: 0,
        }),
        runtime: runtime.clone(),
        owner: owner.clone(),
        clock,
    });
    let engine = source.clone();
    runtime.hook_raw(
        owner,
        dispatch,
        "S_LOGIN",
        HookOptions::default(),
        move |_, _, _, _, _, _| {
            {
                let mut state = engine.state.lock().unwrap();
                state.joined = false;
                state.awaiting = false;
            }
            engine.clear_display();
            engine.clear();
            RawHookOutcome::Pass
        },
    )?;
    for name in ["S_LOAD_TOPO", "S_RETURN_TO_LOBBY"] {
        let engine = source.clone();
        runtime.hook_raw(owner, dispatch, name, HookOptions::default(), move |_, _, _, _, _, _| {
            engine.state.lock().unwrap().settled_at = u64::MAX;
            RawHookOutcome::Pass
        })?;
    }
    let engine = source.clone();
    runtime.hook_raw(
        owner,
        dispatch,
        "S_SPAWN_ME",
        HookOptions::default(),
        move |dispatch, _, _, _, _, _| {
            let join = {
                let mut state = engine.state.lock().unwrap();
                state.settled_at = (engine.clock)().saturating_add(SETTLE_MS);
                if state.joined || state.destroyed {
                    false
                } else {
                    state.joined = true;
                    true
                }
            };
            if join {
                let _ = packet::send(
                    dispatch,
                    "S_JOIN_PRIVATE_CHANNEL",
                    2,
                    json!({"index":6,"channelId":-3,"unk":[],"name":"Ping"}),
                );
                let _ = engine.start(dispatch);
            }
            RawHookOutcome::Pass
        },
    )?;
    for name in ["S_JOIN_PRIVATE_CHANNEL", "C_LEAVE_PRIVATE_CHANNEL"] {
        runtime.hook_parsed(
            owner,
            dispatch,
            name,
            if name.starts_with('S') { 2 } else { 1 },
            HookOptions::default(),
            |_, event, _, _| {
                if event.get("index").map(crate::game_model::value) == Some(json!(6)) {
                    ParsedHookOutcome::Silenced
                } else {
                    ParsedHookOutcome::Pass
                }
            },
        )?;
    }
    runtime.hook_parsed(
        owner,
        dispatch,
        "C_REQUEST_PRIVATE_CHANNEL_INFO",
        2,
        HookOptions::default(),
        |dispatch, event, _, _| {
            if event.get("channelId").map(crate::game_model::value) == Some(json!(-3)) {
                let _ = packet::send(
                    dispatch,
                    "S_REQUEST_PRIVATE_CHANNEL_INFO",
                    2,
                    json!({"owner":true,"password":0,"members":[],"friends":[]}),
                );
                ParsedHookOutcome::Silenced
            } else {
                ParsedHookOutcome::Pass
            }
        },
    )?;
    runtime.hook_parsed(
        owner,
        dispatch,
        "C_CHAT",
        1,
        HookOptions {
            order: -100.0,
            ..Default::default()
        },
        |_, event, _, _| {
            if event.get("channel").map(crate::game_model::value) == Some(json!(17)) {
                ParsedHookOutcome::Silenced
            } else {
                ParsedHookOutcome::Pass
            }
        },
    )?;
    runtime.hook_raw(
        owner,
        dispatch,
        "C_REQUEST_GAMESTAT_PING",
        HookOptions::default(),
        |_, _, _, _, _, _| RawHookOutcome::Silenced,
    )?;
    let engine = source.clone();
    runtime.hook_raw(owner,dispatch,"S_RESPONSE_GAMESTAT_PONG",HookOptions{order:-9999.0,..Default::default()},move|dispatch,_,_,_,_,_|{let last={let mut state=engine.state.lock().unwrap();if !state.enabled||!state.awaiting{return RawHookOutcome::Pass;}state.awaiting=false;state.last};let now=(engine.clock)();let round_trip=i128::from(now)-i128::from(last);engine.publish_display(round_trip);engine.keep(now,now.saturating_sub(last));let color=if round_trip<70{"00FF00"}else if round_trip<100{"CCFF33"}else if round_trip<200{"FFFF00"}else{"FF0000"};let _=packet::send(dispatch,"S_PRIVATE_CHAT",1,json!({"channel":-3,"authorID":0,"authorName":"","message":format!("<font color=\"#{color}\"> {round_trip} ms</font>")}));let _=engine.schedule((1000-round_trip).max(0)as f64);RawHookOutcome::Silenced})?;
    let prefix = services
        .labels
        .get("pinger.js")
        .cloned()
        .filter(|name| !name.is_empty())
        .unwrap_or("pinger.js".into());
    let engine = source.clone();
    runtime.register_command(owner, &["pinger"], move |_, dispatch, args| {
        if args.first().is_some_and(|word| word.eq_ignore_ascii_case("report")) {
            chat.message(dispatch, Some(&prefix), &engine.report())?;
            return Ok(Value::Null);
        }
        let enabled = settings.toggle("enabled", true)?;
        engine.state.lock().unwrap().enabled = enabled;
        if enabled {
            engine.start(dispatch)?;
        } else {
            engine.stop();
        }
        chat.message(
            dispatch,
            Some(&prefix),
            if enabled {
                "Pinger enabled."
            } else {
                "Pinger disabled."
            },
        )?;
        Ok(Value::Null)
    })?;
    let engine = source.clone();
    runtime.on(owner, "game.leave_game", false, move |_, _, _| {
        engine.state.lock().unwrap().joined = false;
        engine.stop();
        Ok(())
    })?;
    let saved = source.clone();
    let restored = source.clone();
    Ok(Port {
        owner: owner.clone(),
        settings: None,
        save: false,
        cleanup: Some(Arc::new(move || {
            source.state.lock().unwrap().destroyed = true;
            source.stop();
        })),
        poll: None,
        save_state: Some(Arc::new(move || {
            let state = saved.state.lock().unwrap();
            json!({"enabled": state.enabled, "joined": state.joined, "last": state.last})
        })),
        restore_state: Some(Arc::new(move |value| {
            let mut state = restored.state.lock().unwrap();
            state.enabled = value["enabled"].as_bool().unwrap_or(true);
            state.joined = value["joined"].as_bool().unwrap_or(false);
            state.last = value["last"].as_u64().unwrap_or(0);
        })),
    })
}
impl Pinger {
    fn keep(&self, now: u64, ping: u64) {
        let mut state = self.state.lock().unwrap();
        if now < state.settled_at {
            return;
        }
        while state.samples.front().is_some_and(|(at, _)| now.saturating_sub(*at) > REPORT_MS) {
            state.samples.pop_front();
        }
        state.samples.push_back((now, ping));
    }
    fn report(&self) -> String {
        let state = self.state.lock().unwrap();
        if !state.enabled {
            "Pinger is off. Type \"pinger\" to turn it on, then ask for a report again.".into()
        } else if !state.joined {
            "Pinger starts measuring after your next loading screen.".into()
        } else {
            report(&state.samples, (self.clock)())
        }
    }
    fn publish_display(&self, sample: i128) {
        if let Ok(value) = u64::try_from(sample) {
            if let Ok(mut slot) = DISPLAY_SAMPLE.lock() {
                *slot = Some((self.display_id, value, Instant::now()));
            }
        }
    }
    fn clear_display(&self) {
        if let Ok(mut slot) = DISPLAY_SAMPLE.lock() {
            if slot.is_some_and(|(id, _, _)| id == self.display_id) {
                *slot = None;
            }
        }
    }
    fn clear(&self) {
        if let Some(timer) = self.state.lock().unwrap().timer.take() {
            self.runtime.clone().cancel_timer(timer);
        }
    }
    fn stop(&self) {
        self.clear_display();
        self.state.lock().unwrap().awaiting = false;
        self.clear();
    }
    fn ready(&self) -> bool {
        let state = self.state.lock().unwrap();
        state.enabled && state.joined && !state.destroyed
    }
    fn schedule(self: &Arc<Self>, delay: f64) -> Result<()> {
        self.clear();
        if !self.ready() {
            return Ok(());
        }
        let weak = Arc::downgrade(self);
        let timer = self.runtime.clone().timer(
            &self.owner,
            crate::js_number::timeout(delay.max(0.0)),
            None,
            move |_, dispatch, _| {
                if let Some(engine) = weak.upgrade() {
                    engine.send(dispatch)?;
                }
                Ok(())
            },
        )?;
        self.state.lock().unwrap().timer = Some(timer);
        Ok(())
    }
    fn send(self: &Arc<Self>, dispatch: &mut Dispatch) -> Result<()> {
        self.state.lock().unwrap().timer = None;
        if !self.ready() {
            return Ok(());
        }
        {
            let mut state = self.state.lock().unwrap();
            state.last = (self.clock)();
            state.awaiting = true;
        }
        packet::send(dispatch, "C_REQUEST_GAMESTAT_PING", 1, json!({}))?;
        self.schedule(24000.0)
    }
    fn start(self: &Arc<Self>, dispatch: &mut Dispatch) -> Result<()> {
        if !self.ready() {
            return Ok(());
        }
        self.state.lock().unwrap().awaiting = false;
        self.clear();
        self.send(dispatch)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One ping a second, the last one just now.
    fn every_second(pings: &[u64]) -> (VecDeque<(u64, u64)>, u64) {
        let samples: VecDeque<_> = pings.iter().enumerate().map(|(i, &ping)| (i as u64 * 1000, ping)).collect();
        let now = samples.back().unwrap().0;
        (samples, now)
    }
    /// The report without its colors.
    fn said(pings: &[u64]) -> String {
        let (samples, now) = every_second(pings);
        let mut text = report(&samples, now);
        while let (Some(start), Some(end)) = (text.find('<'), text.find('>')) {
            text.replace_range(start..=end, "");
        }
        text
    }

    #[test]
    fn only_the_jitter_decides_the_rating() {
        let steady = |ping| vec![ping; 301];
        let shaky = |ping: u64, by: u64| (0..301).map(|i| ping + i % 2 * by).collect::<Vec<u64>>();
        for (pings, name) in [
            (steady(14), "Excellent"), (steady(200), "Excellent"), (steady(350), "Excellent"),
            (shaky(200, 5), "Excellent"), (shaky(14, 6), "Very good"), (shaky(200, 10), "Very good"),
            (shaky(14, 11), "Good"), (shaky(200, 15), "Good"), (shaky(14, 16), "Bad"),
        ] {
            let text = said(&pings);
            assert!(text.ends_with(&format!("no ping spikes. Connection: {name}")), "{text}");
        }
        assert_eq!(
            said(&shaky(14, 40)),
            "Last 5 min: average ping 34 ms, average jitter 40 ms, no ping spikes. Connection: Bad"
        );
    }

    #[test]
    fn spikes_are_counted_and_get_a_comment() {
        // Pings around 20 ms that change by `by`, with spikes of 500 ms.
        let spiky = |by: u64, at: &[usize]| {
            let mut pings: Vec<u64> = (0..301).map(|i| 20 + i % 2 * by).collect();
            for &i in at {
                pings[i] = 500;
            }
            said(&pings)
        };
        assert_eq!(
            spiky(0, &[150]),
            "Last 5 min: average ping 22 ms, average jitter 3 ms, 1 ping spike (worst 500 ms). \
             Connection: Excellent. Smooth most of the time, until a spike hits."
        );
        // Three slow pings in a row are one spike, just like the lone one after them.
        assert!(spiky(0, &[50, 51, 52, 200]).contains(", 2 ping spikes (worst 500 ms). Connection: Very good. Smooth "));
        let often: Vec<usize> = (10..300).step_by(20).collect();
        assert!(spiky(0, &often).ends_with("Connection: Bad. Steady in between, but spikes like that hold it back."));
        assert!(spiky(13, &often).ends_with("Connection: Bad. Decent in between, but spikes like that drag it down."));
        assert!(spiky(30, &often).ends_with("Connection: Bad. Shaky even when it isn't spiking."));
        // What counts is how far it is above the usual ping, not the ping itself.
        assert!(said(&[[250; 20], [349; 20]].concat()).contains(", no ping spikes."));
        assert!(said(&[&[250; 30][..], &[350; 5][..]].concat()).contains(", 1 ping spike (worst 350 ms)."));
    }

    #[test]
    fn the_report_says_how_much_time_it_covers() {
        assert_eq!(said(&[20; 9]), "Not enough pings measured yet. Try again in 30 seconds.");
        assert!(said(&[20; 31]).starts_with("Last 30 sec: "));
        assert!(said(&[20; 121]).starts_with("Last 2 min: "));
        // Anything older than five minutes is left out.
        let mut pings = vec![900; 100];
        pings.extend([20; 301]);
        assert_eq!(said(&pings), "Last 5 min: average ping 20 ms, average jitter 0 ms, no ping spikes. Connection: Excellent");
    }
}
