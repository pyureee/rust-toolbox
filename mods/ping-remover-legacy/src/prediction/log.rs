//! Bounded prediction history, safe log export and source packet diagnostics.
use super::host::{number as n, options, Host};
use anyhow::{Context, Result};
use serde_json::{json, Value};
use std::{
    collections::VecDeque,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex,
    },
};
use toolbox_core::FieldValue as F;
use toolbox_plugin::Dispatch;
/// A recording covers the last 90 seconds, plus some time to type "pr save".
const KEEP_MS: u64 = 100_000;
/// Quiet recordings keep this many rows, however old they are.
const KEEP_ROWS: usize = 1600;
/// Busy raids write about 80 rows a second, so this is only a guard for memory.
const MAX_ROWS: usize = 40_000;
struct State {
    history: VecDeque<(u64, Vec<Value>)>,
    key_listener: Option<u64>,
    second: Option<u64>,
    time: String,
}
pub struct Log {
    root: PathBuf,
    state: Mutex<State>,
    generation: AtomicU64,
}
pub fn valid_name(name: &str) -> bool {
    if name.is_empty() || name.chars().any(|c| c < ' ' || "<>:\"/\\|?*".contains(c)) {
        return false;
    }
    let lower = name.to_ascii_lowercase();
    let first = lower.split('.').next().unwrap_or("");
    !["con", "prn", "aux", "nul"].contains(&first)
        && !((first.starts_with("com") || first.starts_with("lpt"))
            && first.len() == 4
            && (b'1'..=b'9').contains(&first.as_bytes()[3]))
}
pub(crate) fn time_string(timestamp: u64) -> String {
    use chrono::{Datelike, Timelike};
    let Some(time) = i64::try_from(timestamp)
        .ok()
        .and_then(chrono::DateTime::from_timestamp_millis)
        .map(|date| date.with_timezone(&chrono::Local))
    else {
        return timestamp.to_string();
    };
    #[cfg(windows)]
    {
        use windows_sys::Win32::{Foundation::SYSTEMTIME, Globalization::GetTimeFormatEx};
        let system = SYSTEMTIME {
            wYear: time.year() as u16,
            wMonth: time.month() as u16,
            wDayOfWeek: time.weekday().num_days_from_sunday() as u16,
            wDay: time.day() as u16,
            wHour: time.hour() as u16,
            wMinute: time.minute() as u16,
            wSecond: time.second() as u16,
            wMilliseconds: 0,
        };
        let mut output = [0u16; 128];
        let length = unsafe {
            GetTimeFormatEx(
                std::ptr::null(),
                0,
                &system,
                std::ptr::null(),
                output.as_mut_ptr(),
                output.len() as i32,
            )
        };
        if length > 0 {
            return String::from_utf16_lossy(&output[..length as usize - 1]);
        }
    }
    time.format("%H:%M:%S").to_string()
}
fn text(value: &Value) -> String {
    match value {
        Value::Null => "null".into(),
        Value::String(value) => value.clone(),
        Value::Number(value) => value
            .as_u64()
            .map(|value| value.to_string())
            .or_else(|| value.as_i64().map(|value| value.to_string()))
            .unwrap_or_else(|| crate::js_number::display(value.as_f64().unwrap_or(f64::NAN))),
        Value::Bool(value) => value.to_string(),
        value if value.get("__PR_BIGINT").is_some() => {
            value["__PR_BIGINT"].as_str().unwrap_or("").into()
        }
        value => value.to_string(),
    }
}
impl Log {
    pub fn install(root: &Path, host: &Host, dispatch: &mut Dispatch) -> Result<Arc<Self>> {
        let log = Arc::new(Self {
            generation: AtomicU64::new(0),
            root: root.to_owned(),
            state: Mutex::new(State {
                history: VecDeque::new(),
                key_listener: None,
                second: None,
                time: String::new(),
            }),
        });
        let state = Arc::downgrade(&log);
        let weak = host.downgrade();
        host.kernel.commands.add(
            "save",
            Arc::new(move |dispatch, args| {
                let host = weak.upgrade()?;
                let log = state.upgrade().context("Prediction log is closed")?;
                let name = if args.is_empty() {
                    host.now().to_string()
                } else {
                    args.join(" ").trim().to_owned()
                };
                log.save(&host, dispatch, &name)
            }),
        );
        let weak = host.downgrade();
        let debug_log = Arc::downgrade(&log);
        host.kernel.commands.add(
            "debug",
            Arc::new(move |dispatch, _| {
                let host = weak.upgrade()?;
                let mut enabled = false;
                host.kernel.settings.mutate(|settings| {
                    enabled = !crate::settings::truthy(&settings["debug"]);
                    settings["debug"] = json!(enabled);
                });
                let log = debug_log.upgrade().context("Prediction log is closed")?;
                log.stop_keys(&host);
                if enabled {
                    log.state.lock().unwrap().history = VecDeque::new();
                    log.generation.fetch_add(1, Ordering::Relaxed);
                    log.start_keys(&host)?;
                }
                host.kernel.commands.message(
                    dispatch,
                    if enabled {
                        "PR recording on (packets and focused Macro Maker skill keys)"
                    } else {
                        "Debugging has been turned off"
                    },
                )
            }),
        );
        log.debug_hooks(host, dispatch)?;
        Ok(log)
    }
    #[cfg(test)]
    pub fn lines(&self) -> Vec<String> {
        self.render()
    }
    fn render(&self) -> Vec<String> {
        let state = self.state.lock().unwrap();
        let mut entries = state.history.iter().collect::<Vec<_>>();
        // The input queue can drain just after the corresponding network packet.
        entries.sort_by_key(|(at, _)| *at);
        entries
            .into_iter()
            .map(|(_, parts)| parts.iter().map(text).collect::<Vec<_>>().join(" "))
            .collect()
    }
    fn start_keys(self: &Arc<Self>, host: &Host) -> Result<()> {
        let log = Arc::downgrade(self);
        let weak = host.downgrade();
        let start = host.now();
        let generation = self.generation.load(Ordering::Relaxed);
        let id = host.runtime.clone().on(
            &host.owner,
            crate::macro_maker::skill_keys::EVENT,
            false,
            move |_, _, event| {
                let (Some(log), Ok(host)) = (log.upgrade(), weak.upgrade()) else {
                    return Ok(());
                };
                let at = event["at"].as_u64().unwrap_or_else(|| host.now());
                if at < start
                    || !host.kernel.settings.debug()
                    || log.generation.load(Ordering::Relaxed) != generation
                {
                    return Ok(());
                }
                let (Some(key), Some(phase), Some(skills)) = (
                    event["key"].as_str(),
                    event["phase"].as_str(),
                    event["skills"].as_array(),
                ) else {
                    return Ok(());
                };
                let bases = skills
                    .iter()
                    .filter_map(Value::as_u64)
                    .map(|id| id.to_string())
                    .collect::<Vec<_>>()
                    .join(",");
                log.record_at(
                    at,
                    "KEY",
                    vec![json!(format!("physical {phase} key:{key} bases:{bases}"))],
                );
                Ok(())
            },
        )?;
        self.state.lock().unwrap().key_listener = Some(id);
        Ok(())
    }
    fn stop_keys(&self, host: &Host) {
        let listener = self.state.lock().unwrap().key_listener.take();
        if let Some(id) = listener {
            host.runtime.clone().off(id);
        }
    }
    pub fn debug(&self, host: &Host, category: &str, parts: Vec<Value>) {
        self.record(host, category, parts, false);
    }
    pub fn error(&self, host: &Host, category: &str, parts: Vec<Value>) {
        self.record(host, category, parts, true);
    }
    fn record(&self, host: &Host, category: &str, parts: Vec<Value>, _error: bool) {
        if !host.kernel.settings.flag("debug") {
            return;
        }
        self.record_at(host.now(), category, parts);
    }
    fn record_at(&self, now: u64, category: &str, parts: Vec<Value>) {
        let mut state = self.state.lock().unwrap();

        if state.second != Some(now / 1000) {
            state.second = Some(now / 1000);
            state.time = time_string(now);
        }
        let prefix = format!("[PR][{}][{}][{category}]", state.time, now % 100000);
        let mut row = vec![json!(prefix)];
        row.extend(parts);
        state.history.push_back((now, row));
        while state.history.len() > MAX_ROWS
            || state.history.len() > KEEP_ROWS
                && state.history.front().is_some_and(|(at, _)| at + KEEP_MS < now)
        {
            state.history.pop_front();
        }
    }
    pub fn diagnostic(&self, host: &Host, _dispatch: &mut Dispatch, name: &str) -> Result<()> {
        self.error(
            host,
            "DIAGNOSTIC",
            vec![json!(name), json!("Use pr save to export the current log.")],
        );
        Ok(())
    }
    fn save(&self, host: &Host, dispatch: &mut Dispatch, name: &str) -> Result<()> {
        if self.state.lock().unwrap().history.len()==0 {
            return host.kernel.commands.message(dispatch,"No PR capture recorded. Use pr debug to start recording.");
        }
        let name = name.trim();
        if !valid_name(name) {
            return host.kernel.commands.message(
                dispatch,
                "Choose a log file name without folders or reserved characters.",
            );
        }
        let result = (|| -> Result<()> {
            let lines = self.render().join("\n");
            let directory = self.root.join("logs");
            std::fs::create_dir_all(&directory)?;
            std::fs::write(directory.join(format!("{name}.txt")), lines)?;
            Ok(())
        })();
        match result {
            Ok(()) => host
                .kernel
                .commands
                .message(dispatch, &format!("Saved log to [PR]/logs/{name}.txt")),
            Err(error) => host
                .kernel
                .commands
                .message(dispatch, &format!("Could not save log: {error}")),
        }
    }
    fn debug_hooks(self: &Arc<Self>, host: &Host, dispatch: &mut Dispatch) -> Result<()> {
        let definitions: Vec<Value> =
            serde_json::from_str(include_str!("../../assets/prediction-debug-packets.json"))?;
        for spec in definitions {
            let name = spec["name"]
                .as_str()
                .context("Debug packet name")?
                .to_owned();
            let version = host.kernel.packets.get(&name, None)?;
            let log = self.clone();
            let owner = host.owner.clone();
            let host = host.clone();
            let cached = Mutex::new(None::<(u64, String)>);
            let category = name.clone();
            host.runtime.clone().hook_lazy_readonly(
                &owner,
                dispatch,
                &name,
                version,
                options(-100., None, Some(false)),
                move |dispatch, view, fake, _| {
                    if !host.kernel.settings.debug() {
                        return None;
                    }
                    let Ok(fields) = view.parsed(dispatch) else {
                        return None;
                    };
                    if let Some(key) = spec["gameId"].as_str() {
                        if !fields
                            .get(key)
                            .and_then(F::as_u64)
                            .is_some_and(|id| host.kernel.library.is_me(id))
                        {
                            return None;
                        }
                    }
                    let message = packet_line(&category, &spec, fields, fake)?;
                    {
                        let mut last = cached.lock().unwrap();
                        let generation = log.generation.load(Ordering::Relaxed);
                        if spec["cache"] == true
                            && last.as_ref().is_some_and(|(previous, text)| {
                                *previous == generation && text == &message
                            })
                        {
                            return None;
                        }
                        *last = Some((generation, message.clone()));
                    }
                    log.debug(&host, &category, vec![json!(message)]);
                    None
                },
            )?;
        }
        Ok(())
    }
    pub fn close(&self, host: &Host) {
        self.stop_keys(host);
        host.kernel.commands.remove("save");
        host.kernel.commands.remove("debug");
    }
}
/// One packet as a line of the log, or nothing when the list leaves it out.
pub(crate) fn packet_line(
    name: &str,
    spec: &Value,
    fields: &std::collections::BTreeMap<toolbox_core::Name, F>,
    fake: bool,
) -> Option<String> {
    let values = format_values(&Value::Array(selected_debug_values(fields, spec)?));
    let origin = if fake { "F" } else { "R" };
    let direction = if name.starts_with('C') {
        format!("{origin}->")
    } else {
        format!("<-{origin}")
    };
    let line = spec["fields"]
        .as_array()?
        .iter()
        .filter_map(Value::as_str)
        .zip(values.as_array()?)
        .map(|(key, value)| {
            let label = spec["fieldRename"][key].as_str().unwrap_or(key);
            format!("{label}:{}", text(value))
        })
        .collect::<Vec<_>>()
        .join(" ");
    Some(format!("{direction} {line}"))
}
fn selected_debug_values(
    fields: &std::collections::BTreeMap<toolbox_core::Name, F>,
    spec: &Value,
) -> Option<Vec<Value>> {
    // The history schema selects a few fields, often from a nested reaction.
    // Do not copy unrelated packet arrays just to discard them immediately.
    let event = match spec["overrideEvent"].as_str() {
        Some(key) => fields.get(key).and_then(|field| {
            if let F::Object(value) = field {
                Some(value)
            } else {
                None
            }
        }),
        None => Some(fields),
    };
    let get = |key: &str| {
        event
            .and_then(|event| event.get(key))
            .map(debug_value)
            .unwrap_or(Value::Null)
    };
    for (key, value) in spec["requiresValue"].as_object().into_iter().flatten() {
        if get(key) != *value {
            return None;
        }
    }
    Some(
        spec["fields"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(|key| {
                let mut value = get(key);
                if let Some(selector) = spec["fieldSelector"][key].as_str() {
                    value = value
                        .get_mut(selector)
                        .map(Value::take)
                        .unwrap_or(Value::Null);
                }
                value
            })
            .collect(),
    )
}
fn debug_value(field: &F) -> Value {
    match field {
        F::UInt64(value) => json!({"__PR_BIGINT":value.to_string()}),
        F::Int64(value) => json!({"__PR_BIGINT":value.to_string()}),
        F::Array(values) => Value::Array(values.iter().map(debug_value).collect()),
        F::Object(values) => Value::Object(
            values
                .iter()
                .map(|(key, value)| (key.to_string(), debug_value(value)))
                .collect(),
        ),
        value => crate::game_model::value(value),
    }
}
fn bigints(value: Value) -> Value {
    match value {
        Value::Object(mut values) => {
            if let Some(Value::String(value)) = values.remove("__PR_BIGINT") {
                return json!(format!("BI/-{value}"));
            }
            Value::Object(
                values
                    .into_iter()
                    .map(|(key, value)| (key, bigints(value)))
                    .collect(),
            )
        }
        Value::Array(values) => Value::Array(values.into_iter().map(bigints).collect()),
        value => value,
    }
}
fn fixed_three(value: f64) -> f64 {
    if !value.is_finite() || value.abs() >= 1e21 {
        return value;
    }
    let bits = value.abs().to_bits();
    let exponent = ((bits >> 52) & 0x7ff) as i32;
    let mantissa = (bits & 0x000f_ffff_ffff_ffff) | if exponent == 0 { 0 } else { 1u64 << 52 };
    let shift = if exponent == 0 {
        -1074
    } else {
        exponent - 1023 - 52
    };
    let numerator = u128::from(mantissa) * 1000;
    let rounded = if shift >= 0 {
        numerator << shift
    } else {
        let shift = (-shift) as u32;
        if shift >= 128 {
            0
        } else {
            let integer = numerator >> shift;
            let mask = (1u128 << shift) - 1;
            integer + u128::from((numerator & mask) >= (1u128 << (shift - 1)))
        }
    };
    (rounded as f64 / 1000.).copysign(value)
}
fn format_values(value: &Value) -> Value {
    if value.get("__PR_BIGINT").is_some() {
        return value.clone();
    }
    if value.is_object() && ["x", "y", "z"].iter().all(|key| value.get(*key).is_some()) {
        return json!(["x", "y", "z"]
            .iter()
            .map(|key| crate::js_number::display((n(&value[*key]) + 0.5).floor()))
            .collect::<Vec<_>>()
            .join(":"));
    }
    let format = |value: &Value| match value {
        Value::Number(value) => json!(fixed_three(value.as_f64().unwrap_or(f64::NAN))),
        Value::Bool(value) => json!(u8::from(*value)),
        Value::Array(_) | Value::Object(_) => {
            if value.get("__PR_BIGINT").is_some() {
                return value.clone();
            }
            let formatted = format_values(value);
            if formatted.is_string() {
                formatted
            } else {
                json!(bigints(formatted).to_string())
            }
        }
        value => value.clone(),
    };
    match value {
        Value::Array(values) => Value::Array(values.iter().map(format).collect()),
        Value::Object(values) => Value::Object(
            values
                .iter()
                .map(|(key, value)| (key.clone(), format(value)))
                .collect(),
        ),
        value => value.clone(),
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn packet_history_selects_nested_fields_keeps_bigints_and_applies_filters() {
        let reaction = std::collections::BTreeMap::from([
            ("kind".into(), F::UInt32(1)),
            ("gameId".into(), F::UInt64(123)),
            (
                "skill".into(),
                F::Object(std::collections::BTreeMap::from([(
                    "id".into(),
                    F::UInt32(360100),
                )])),
            ),
            ("irrelevant".into(), F::Bytes(vec![0; 100_000])),
        ]);
        let fields = std::collections::BTreeMap::from([("reaction".into(), F::Object(reaction))]);
        let mut spec = json!({"overrideEvent":"reaction","requiresValue":{"kind":1},"fields":["gameId","skill","absent"],"fieldSelector":{"skill":"id"}});
        assert_eq!(
            selected_debug_values(&fields, &spec),
            Some(vec![
                json!({"__PR_BIGINT":"123"}),
                json!(360100),
                Value::Null
            ])
        );
        spec["requiresValue"]["kind"] = json!(2);
        assert!(selected_debug_values(&fields, &spec).is_none());
    }
    #[test]
    fn source_rounding_and_export_names() {
        assert_eq!(fixed_three(1.0625), 1.063);
        assert_eq!(fixed_three(-1.0625), -1.063);
        assert_eq!(fixed_three(0.0001), 0.);
        for name in ["CON", "con.txt", "x/y", "a:b", "com1", "lPt9.txt", ""] {
            assert!(!valid_name(name));
        }
        assert!(valid_name("boomerang-last-failure"));
        assert!(valid_name("戰鬥記錄"));
    }
    #[test]
    fn physical_skill_keys_share_pr_clock_and_stop_with_debug() {
        use crate::macro_maker::skill_keys::EVENT;
        use crate::prediction::test_support::Rig;
        let Some(mut r) = Rig::new(11) else { return; };
        let log = Log::install(&r.root(), &r.host, &mut r.dispatch).unwrap();
        let mut runtime = r.host.runtime.clone();
        let toggle = ["pr".into(), "debug".into()];
        assert!(!runtime.has_listeners(EVENT));
        runtime.execute(&mut r.dispatch, &toggle).unwrap();
        assert!(runtime.has_listeners(EVENT));
        let profile = crate::macro_maker::definition::Definition::compile(json!({
            "skills":{"21":{"enabled":true,"key":"r","repeater":true}}
        }))
        .unwrap();
        let mut trace = crate::macro_maker::skill_keys::Trace::default();
        let mut key = |t| {
            trace
                .observe(
                    Some(&profile),
                    &crate::input::Event {
                        code: 82,
                        down: true,
                        repeat: false,
                        focused: true,
                        modifiers: 0,
                    },
                    Some(t),
                    true,
                )
                .unwrap()
        };
        let start = r.host.now();
        r.advance(8);
        log.debug(&r.host, "PACKET", vec![json!("skill:210100")]);
        runtime.emit(&mut r.dispatch, EVENT, &key(start - 1));
        runtime.emit(&mut r.dispatch, EVENT, &key(start + 3));
        let lines = log.lines();
        assert_eq!(lines.len(), 2);
        assert!(lines[0].contains("[1003][KEY] physical down key:r bases:21"));
        assert!(lines[1].contains("[1008][PACKET]"));
        for _ in 0..405 {
            log.debug(&r.host, "TEST", vec![]);
        }
        runtime.execute(&mut r.dispatch, &toggle).unwrap();
        assert!(!runtime.has_listeners(EVENT));
        runtime.emit(&mut r.dispatch, EVENT, &key(start + 10));
        runtime
            .execute(
                &mut r.dispatch,
                &["pr".into(), "save".into(), "keys".into()],
            )
            .unwrap();
        let saved = std::fs::read_to_string(r.root().join("logs/keys.txt")).unwrap();
        assert_eq!(saved.lines().count(), 407);
        assert_eq!(saved.matches("[KEY]").count(), 1);
        assert!(r.chat.take_console_logs().is_empty());
        runtime.execute(&mut r.dispatch, &toggle).unwrap();
        assert!(log.lines().is_empty());
        log.close(&r.host);
        assert!(!runtime.has_listeners(EVENT));
    }

    #[test]
    fn pr_debug_records_only_when_on_without_publishing_to_toolbox_log() {
        use crate::prediction::test_support::Rig;
        let Some(mut rig) = Rig::new(11) else { return; };
        rig.host
            .kernel
            .settings
            .mutate(|value| value["debug"] = json!(false));
        let log = Log::install(&rig.root(), &rig.host, &mut rig.dispatch).unwrap();
        rig.chat.take_console_logs();
        log.debug(&rig.host, "OFF", vec![json!("must not be recorded")]);
        log.error(
            &rig.host,
            "OFF_ERROR",
            vec![json!("also private and disabled")],
        );
        assert_eq!(log.state.lock().unwrap().history.len(), 0);
        assert!(rig.chat.take_console_logs().is_empty());
        assert!(!rig.root().join("logs").exists());
        rig.host.runtime.execute(&mut rig.dispatch,&["pr".into(),"save".into(),"empty".into()]).unwrap();
        assert!(!rig.root().join("logs").exists(),"Saving without a capture must not create a file");
        rig.host
            .runtime
            .execute(&mut rig.dispatch, &["pr".into(), "debug".into()])
            .unwrap();
        assert!(rig.host.kernel.settings.flag("debug"));
        for _ in 0..2 {
            log.debug(&rig.host, "SPEED", vec![json!("same captured event")]);
        }
        log.error(&rig.host, "PRIVATE_ERROR", vec![json!("captured while on")]);
        assert_eq!(log.state.lock().unwrap().history.len(), 3);
        assert!(
            rig.chat.take_console_logs().is_empty(),
            "PR recording leaked into Toolbox Log"
        );
        rig.host
            .runtime
            .execute(&mut rig.dispatch, &["pr".into(), "debug".into()])
            .unwrap();
        assert!(!rig.host.kernel.settings.flag("debug"));
        log.debug(&rig.host, "OFF", vec![json!("must not be recorded")]);
        log.diagnostic(&rig.host, &mut rig.dispatch, "disabled-diagnostic")
            .unwrap();
        assert_eq!(log.state.lock().unwrap().history.len(), 3);
        rig.host
            .runtime
            .execute(
                &mut rig.dispatch,
                &["pr".into(), "save".into(), "manual-test".into()],
            )
            .unwrap();
        let saved = std::fs::read_to_string(rig.root().join("logs/manual-test.txt")).unwrap();
        assert_eq!(saved.lines().count(), 3);
        assert_eq!(saved.matches("same captured event").count(), 2);
        assert!(!saved.contains("must not be recorded"));
        assert!(!saved.contains("disabled-diagnostic"));
        assert!(
            rig.chat.take_console_logs().is_empty(),
            "PR save status leaked into Toolbox Log"
        );
        rig.host
            .runtime
            .execute(&mut rig.dispatch, &["pr".into(), "debug".into()])
            .unwrap();
        assert_eq!(
            log.state.lock().unwrap().history.len(),
            0,
            "New recording must start fresh"
        );
        // A busy fight: 80 rows a second for two minutes.
        for i in 0..9600u64 {
            log.record_at(rig.host.now() + i * 1000 / 80, "ENTRY", vec![json!(i)]);
        }
        rig.host
            .runtime
            .execute(&mut rig.dispatch, &["pr".into(), "save".into()])
            .unwrap();
        let saved = std::fs::read_to_string(
            rig.root()
                .join("logs")
                .join(format!("{}.txt", rig.host.now())),
        )
        .unwrap();
        assert_eq!(saved.lines().count(), 8001, "The last 100 seconds");
        assert!(saved.lines().next().unwrap().ends_with("[ENTRY] 1599"));
        assert!(saved.lines().last().unwrap().ends_with("[ENTRY] 9599"));
        // A quiet recording keeps older rows, and there is always a limit.
        let mut later = rig.host.now() + 1_000_000;
        for _ in 0..2000 {
            later += 1000;
            log.record_at(later, "ENTRY", vec![]);
        }
        assert_eq!(log.state.lock().unwrap().history.len(), KEEP_ROWS);
        for _ in 0..MAX_ROWS + 10 {
            log.record_at(later, "ENTRY", vec![]);
        }
        assert_eq!(log.state.lock().unwrap().history.len(), MAX_ROWS);
        rig.host
            .runtime
            .execute(
                &mut rig.dispatch,
                &["pr".into(), "save".into(), "../bad".into()],
            )
            .unwrap();
        assert!(!rig.root().join("bad.txt").exists());
        assert!(rig.chat.take_console_logs().is_empty());
    }
}
