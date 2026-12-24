//! Shows your ping in a chat channel of its own, and tells you how good your connection is.
mod boss_fight;

use anyhow::Result;
use boss_fight::Tracker;
use serde_json::{json, Value};
use std::{
    collections::VecDeque,
    path::Path,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex,
    },
    time::{SystemTime, UNIX_EPOCH},
};
use toolbox_plugin::{
    chat::Chat,
    packet,
    ports::{Millis, Port, Services},
    runtime::{Owner, Runtime},
    Dispatch, HookFilter, HookOptions, ParsedHookOutcome, RawHookOutcome,
};

const ID: &str = "pinger.js";
/// How much of the connection `pinger report` covers.
const REPORT_MS: u64 = 5 * 60 * 1000;
/// Pings are slow on any connection while the game loads, so the ones during a loading screen and
/// this long after it are left out of the report.
const SETTLE_MS: u64 = 15_000;
/// A ping this far above the usual one is a spike.
const SPIKE_MS: u64 = 100;
/// Fewer pings than this say nothing yet.
const REPORT_PINGS: usize = 10;

/// The setting for a report after each boss fight.
const AFTER_BOSS: &str = "reportAfterBoss";

/// The last ping, for the app to show: see [`display`]. 0 is none.
const DISPLAY: &str = "pinger.js.display";
const DISPLAY_PING_BITS: u32 = 20;

/// When a ping came back (milliseconds since 1970) and, in the lowest 20 bits, how long it took.
/// The app shows it for three seconds.
fn display(at: u64, ping: u64) -> u64 {
    at << DISPLAY_PING_BITS | ping.min((1 << DISPLAY_PING_BITS) - 1)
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
fn duration(seconds: u64) -> String {
    match (seconds / 60, seconds % 60) {
        (0, seconds) => format!("{seconds} sec"),
        (minutes, 0) => format!("{minutes} min"),
        (minutes, seconds) => format!("{minutes} min {seconds} sec"),
    }
}
/// The report after a boss fight. Very short fights have too few pings to say anything.
fn boss_report(ms: u64, pings: &[u64]) -> Option<String> {
    (pings.len() >= REPORT_PINGS).then(|| format!("Boss fight ({}): {}", duration(ms.div_ceil(1000)), summary(pings)))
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
    format!("Last {time}: {}", summary(&pings))
}
/// What there is to say about these pings.
fn summary(pings: &[u64]) -> String {
    let (average, jitter) = average_and_jitter(pings);
    let (name, color) = rating(jitter);
    let (spikes, comment) = spikes(pings, jitter);
    format!(
        "average ping {average} ms, average jitter <font color=\"#{color}\">{jitter} ms</font>, \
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
    boss: Tracker,
}
struct Pinger {
    /// [`DISPLAY`], and what this connection put there last.
    display: Arc<AtomicU64>,
    displayed: AtomicU64,
    state: Mutex<State>,
    runtime: Runtime,
    owner: Owner,
    clock: Millis,
    settings: Arc<toolbox_plugin::settings::Settings>,
    chat: Arc<Chat>,
    prefix: String,
}
fn install(
    _root: &Path,
    runtime: &mut Runtime,
    owner: &Owner,
    dispatch: &mut Dispatch,
    chat: Arc<Chat>,
    clock: Millis,
    services: &Services,
) -> Result<Port> {
    let settings = services.settings.get(ID)?;
    let prefix = services.label(ID, ID);
    let source = Arc::new(Pinger {
        display: services.settings.number(DISPLAY),
        displayed: AtomicU64::new(0),
        state: Mutex::new(State {
            enabled: settings.enabled("enabled"),
            joined: false,
            awaiting: false,
            last: 0,
            timer: None,
            destroyed: false,
            samples: VecDeque::new(),
            settled_at: 0,
            boss: Tracker::default(),
        }),
        runtime: runtime.clone(),
        owner: owner.clone(),
        clock,
        settings: settings.clone(),
        chat: chat.clone(),
        prefix: prefix.clone(),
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
                state.boss = Tracker::default();
            }
            engine.clear_display();
            engine.clear();
            RawHookOutcome::Pass
        },
    )?;
    for name in ["S_LOAD_TOPO", "S_RETURN_TO_LOBBY"] {
        let engine = source.clone();
        runtime.hook_raw(owner, dispatch, name, HookOptions::default(), move |_, _, _, _, _, _| {
            let now = (engine.clock)();
            let mut state = engine.state.lock().unwrap();
            state.settled_at = u64::MAX;
            state.boss.left(now);
            RawHookOutcome::Pass
        })?;
    }
    source.watch_bosses(runtime, dispatch)?;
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
                if event.get("index").map(toolbox_plugin::game_model::value) == Some(json!(6)) {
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
            if event.get("channelId").map(toolbox_plugin::game_model::value) == Some(json!(-3)) {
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
            if event.get("channel").map(toolbox_plugin::game_model::value) == Some(json!(17)) {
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
    runtime.hook_raw(owner,dispatch,"S_RESPONSE_GAMESTAT_PONG",HookOptions{order:-9999.0,..Default::default()},move|dispatch,_,_,_,_,_|{let last={let mut state=engine.state.lock().unwrap();if !state.enabled||!state.awaiting{return RawHookOutcome::Pass;}state.awaiting=false;state.last};let now=(engine.clock)();let round_trip=i128::from(now)-i128::from(last);engine.publish_display(round_trip);let fight=engine.keep(now,last);let color=if round_trip<70{"00FF00"}else if round_trip<100{"CCFF33"}else if round_trip<200{"FFFF00"}else{"FF0000"};let _=packet::send(dispatch,"S_PRIVATE_CHAT",1,json!({"channel":-3,"authorID":0,"authorName":"","message":format!("<font color=\"#{color}\"> {round_trip} ms</font>")}));if let Some(text)=fight{let _=engine.chat.message(dispatch,Some(&engine.prefix),&text);}let _=engine.schedule((1000-round_trip).max(0)as f64);RawHookOutcome::Silenced})?;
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
        {
            let mut state = engine.state.lock().unwrap();
            state.joined = false;
            state.boss = Tracker::default();
        }
        engine.stop();
        Ok(())
    })?;
    let saved = source.clone();
    let restored = source.clone();
    Ok(Port {
        cleanup: Some(Arc::new(move || {
            source.state.lock().unwrap().destroyed = true;
            source.stop();
        })),
        save_state: Some(Arc::new(move || {
            let state = saved.state.lock().unwrap();
            json!({"enabled": state.enabled, "joined": state.joined, "last": state.last,
                "me": state.boss.me.to_string(), "combat": state.boss.combat})
        })),
        restore_state: Some(Arc::new(move |value| {
            let mut state = restored.state.lock().unwrap();
            state.enabled = value["enabled"].as_bool().unwrap_or(true);
            state.joined = value["joined"].as_bool().unwrap_or(false);
            state.last = value["last"].as_u64().unwrap_or(0);
            state.boss.me = value["me"].as_str().and_then(|id| id.parse().ok()).unwrap_or(0);
            state.boss.combat = value["combat"] == true;
        })),
        ..Port::new(owner)
    })
}
impl Pinger {
    /// Follows the bosses around you, and whether you are in combat.
    fn watch_bosses(self: &Arc<Self>, runtime: &mut Runtime, dispatch: &mut Dispatch) -> Result<()> {
        let status = if dispatch.major_patch_version() >= 108 { 4 } else { 3 };
        for (name, version, who, values) in [
            ("S_SPAWN_ME", 3, "gameId", ["", ""]),
            ("S_USER_STATUS", status, "gameId", ["status", ""]),
            ("S_BOSS_GAGE_INFO", 3, "id", ["curHp", "maxHp"]),
            ("S_CREATURE_LIFE", 3, "gameId", ["alive", ""]),
            ("S_DESPAWN_NPC", 3, "gameId", ["type", ""]),
        ] {
            let layout = dispatch.flat_layout(name, Some(version))?;
            let field = |name: &str| layout.as_ref().and_then(|layout| layout.field(name));
            let (who_field, value_fields) = (field(who), values.map(field));
            let engine = self.clone();
            // Other mods may hide or replace the boss's health bar.
            let options = HookOptions {
                order: -9999.0,
                filter: HookFilter { silenced: None, ..Default::default() },
                ..Default::default()
            };
            runtime.hook_lazy_readonly(&self.owner, dispatch, name, version, options, move |dispatch, view, _, _| {
                let (id, [a, b]) = if let (Some(field), Some(reader)) = (who_field, view.flat()) {
                    let read = |field| reader.read_i64(field).or_else(|| reader.read_bool(field).map(i64::from));
                    (reader.read_u64(field).unwrap_or(0), value_fields.map(|field| field.and_then(read).unwrap_or(0)))
                } else {
                    let fields = view.parsed(dispatch).ok()?;
                    let read = |name: &str| match fields.get(name).map(toolbox_plugin::game_model::value) {
                        Some(Value::Bool(on)) => i64::from(on),
                        Some(Value::String(text)) => text.parse().unwrap_or(0),
                        Some(value) => value.as_i64().or_else(|| value.as_u64().map(|value| value as i64)).unwrap_or(0),
                        None => 0,
                    };
                    (read(who) as u64, values.map(read))
                };
                let mut state = engine.state.lock().unwrap();
                let boss = &mut state.boss;
                if name == "S_USER_STATUS" && id != boss.me {
                    return None;
                }
                let now = (engine.clock)();
                match name {
                    "S_SPAWN_ME" => boss.me = id,
                    "S_USER_STATUS" => boss.combat(a == 1, now),
                    "S_BOSS_GAGE_INFO" if b > 0 => boss.boss(id, a, b, now),
                    "S_CREATURE_LIFE" if a == 0 => boss.gone(id, true, now),
                    "S_DESPAWN_NPC" => boss.gone(id, a == 5, now),
                    _ => {}
                }
                None
            })?;
        }
        Ok(())
    }
    /// Keeps a ping, and returns the report if a boss fight is over.
    fn keep(&self, now: u64, sent: u64) -> Option<String> {
        let ping = now.saturating_sub(sent);
        let mut state = self.state.lock().unwrap();
        if now >= state.settled_at {
            state.boss.ping(sent, ping);
            while state.samples.front().is_some_and(|(at, _)| now.saturating_sub(*at) > REPORT_MS) {
                state.samples.pop_front();
            }
            state.samples.push_back((now, ping));
        } else if state.settled_at == u64::MAX {
            // Nobody reads the chat in a loading screen.
            return None;
        }
        let fight = state.boss.finished(now).and_then(|fight| boss_report(fight.ms, &fight.pings));
        fight.filter(|_| self.settings.enabled(AFTER_BOSS))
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
        if let (Ok(ping), Ok(now)) = (u64::try_from(sample), SystemTime::now().duration_since(UNIX_EPOCH)) {
            let value = display(now.as_millis() as u64, ping);
            self.displayed.store(value, Ordering::Release);
            self.display.store(value, Ordering::Release);
        }
    }
    fn clear_display(&self) {
        // Another connection may have put its own ping there.
        let mine = self.displayed.swap(0, Ordering::AcqRel);
        let _ = self.display.compare_exchange(mine, 0, Ordering::AcqRel, Ordering::Acquire);
    }
    fn clear(&self) {
        if let Some(timer) = self.state.lock().unwrap().timer.take() {
            self.runtime.clone().cancel_timer(timer);
        }
    }
    fn stop(&self) {
        self.clear_display();
        {
            let mut state = self.state.lock().unwrap();
            state.awaiting = false;
            // Without pings there is nothing to say about it.
            state.boss.forget();
        }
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
            toolbox_plugin::js_number::timeout(delay.max(0.0)),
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

toolbox_plugin::export!("pinger.js", toolbox_plugin_pinger_js, install);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_app_gets_the_time_and_the_ping_in_one_number() {
        let value = display(1_800_000_000_000, 42);
        assert_eq!((value >> 20, value & 0xF_FFFF), (1_800_000_000_000, 42));
        assert_eq!(display(1, u64::MAX), (1 << 20) + 0xF_FFFF);
    }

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
    fn a_boss_report_covers_the_whole_fight() {
        // Longer than the five minutes of the other report.
        let text = boss_report(432_000, &[20; 432]).unwrap();
        assert!(text.starts_with("Boss fight (7 min 12 sec): average ping 20 ms, "), "{text}");
        assert!(boss_report(120_000, &[20; 120]).unwrap().starts_with("Boss fight (2 min): "));
        assert!(boss_report(12_000, &[20; 12]).unwrap().starts_with("Boss fight (12 sec): "));
        assert_eq!(boss_report(9_000, &[20; 9]), None);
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
