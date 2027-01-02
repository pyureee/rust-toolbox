use crate::{definition::Definition, skill_keys};
use toolbox_plugin::{
    chat::Chat,
    game_model::Model,
    library_state::Library,
    ports::{Millis, Services},
    runtime::{Owner, Runtime},
    transport::WakeSlot,
    Dispatch,
};
use anyhow::{Context, Result};
use serde_json::{json, Value};
use std::{
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering},
        Arc, Mutex,
    },
};
use toolbox_plugin::{FastHashMap as HashMap, FastHashSet as HashSet};
use toolbox_input::{self as input, Binding, Event, Gesture, Session};
mod late;
mod priest;
struct State {
    skill_keys: skill_keys::Trace,
    file: Option<String>,
    pending_restore: Option<String>,
    definition: Option<Arc<Definition>>,
    input: Option<Arc<dyn Session>>,
    running: bool,
    enabled: bool,
    compiled: bool,
    reloading: bool,
    debug: bool,
    abnormal_debug: bool,
    generation: u64,
    timers: HashSet<u64>,
    physical_repeaters: HashMap<String, u64>,
    cooldowns: HashMap<u32, (u64, f64)>,
    last_cast: Arc<AtomicU32>,
    emulated: HashMap<u32, bool>,
    last_time: Option<u64>,
    last_speed: Option<f64>,
    repeater_enabled: bool,
    repeater_flag: Arc<AtomicBool>,
    repeater_gen: Arc<AtomicU64>,
    /// Repeaters the input thread was given. A dead one has ended.
    independent_repeats: HashMap<String, std::sync::Weak<()>>,
    hook_observes_chat: bool,
    late: late::Late,
}
/// The time between two presses of a held key, and how long a click lasts. The game looks at its
/// keys once per picture: more often only fills its queue, and it goes on after the key was let go.
const REPEAT_MS: u64 = 5;
pub(super) struct Engine {
    state: Mutex<State>,
    root: PathBuf,
    config: Value,
    runtime: Runtime,
    owner: Owner,
    clock: Millis,
    model: Arc<Model>,
    library: Arc<Library>,
    chat: Arc<Chat>,
    prefix: String,
    pid: u32,
    factory: Arc<dyn input::Factory>,
    wake: WakeSlot,
    game: Arc<toolbox_plugin::game::GameState>,
    lancer_blocks_predicted: Arc<AtomicBool>,
    pub(super) chat_box: Arc<input::ChatBox>,
    pub(super) abnormal_debug_flag: AtomicBool,
    priest: Mutex<priest::Priest>,
    settings: Arc<toolbox_plugin::settings::Bank>,
    /// The skill that the Priest helper is sending right now, for NGSP; see [`priest::replayed`].
    replay: Arc<AtomicU64>,
}
fn num(value: Option<&Value>) -> f64 {
    value.map(toolbox_plugin::js_number::number).unwrap_or(f64::NAN)
}
fn jsmax(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else {
        a.max(b)
    }
}
fn list(value: Option<&Value>) -> Vec<Value> {
    match value {
        Some(Value::Array(values)) => values.clone(),
        Some(value) => vec![value.clone()],
        None => vec![],
    }
}
fn parsed_ids(value: Option<&Value>) -> Vec<u32> {
    list(value)
        .iter()
        .map(|value| toolbox_plugin::js_number::parse_int(&js_string(value), None))
        .filter(|number| !number.is_nan())
        .map(|number| number as u32)
        .collect()
}
fn js_string(value: &Value) -> String {
    match value {
        Value::String(value) => value.clone(),
        Value::Number(value) => toolbox_plugin::js_number::display(value.as_f64().unwrap_or(f64::NAN)),
        Value::Null => "null".into(),
        value => value.to_string(),
    }
}
impl Engine {
    pub fn new(
        root: &Path,
        config: Value,
        runtime: Runtime,
        owner: Owner,
        clock: Millis,
        model: Arc<Model>,
        library: Arc<Library>,
        chat: Arc<Chat>,
        services: &Services,
    ) -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::new(State {
                skill_keys: Default::default(),
                file: None,
                pending_restore: None,
                definition: None,
                input: None,
                running: false,
                enabled: toolbox_plugin::settings::truthy(&config["enabled"]),
                compiled: false,
                reloading: false,
                debug: false,
                abnormal_debug: false,
                generation: 0,
                timers: HashSet::default(),
                physical_repeaters: HashMap::default(),
                cooldowns: HashMap::default(),
                last_cast: Arc::new(AtomicU32::new(0)),
                emulated: HashMap::default(),
                last_time: None,
                last_speed: None,
                repeater_enabled: !toolbox_plugin::settings::truthy(&config["repeaterStartSuspended"]),
                repeater_flag: Arc::new(AtomicBool::new(
                    !toolbox_plugin::settings::truthy(&config["repeaterStartSuspended"]),
                )),
                repeater_gen: Arc::new(AtomicU64::new(0)),
                independent_repeats: HashMap::default(),
                hook_observes_chat: false,
                late: Default::default(),
            }),
            root: root.to_owned(),
            config,
            runtime,
            owner,
            clock,
            model,
            library,
            chat,
            prefix: services
                .labels
                .get("macro-maker")
                .filter(|s| !s.is_empty())
                .cloned()
                .unwrap_or_else(|| "Macro-Maker".into()),
            pid: services
                .client
                .as_ref()
                .map(|client| client.game_pid)
                .unwrap_or(0),
            factory: input::factory(&services.wake),
            wake: services.wake.clone(),
            game: services.game.clone(),
            lancer_blocks_predicted: services.lancer_blocks_predicted.clone(),
            chat_box: Default::default(),
            abnormal_debug_flag: AtomicBool::new(false),
            priest: Default::default(),
            settings: services.settings.clone(),
            replay: services.settings.number(&format!("macro-replay:{}", services.client.as_ref().map_or(0, |client| client.client_id))),
        })
    }
    fn message(&self, dispatch: &mut Dispatch, message: &str) -> Result<()> {
        self.chat.message(dispatch, Some(&self.prefix), message)
    }
    pub fn stop(&self, reset: bool) {
        self.priest_stop(reset);
        let (input, timers) = {
            let mut state = self.state.lock().unwrap();
            state.generation = state.generation.wrapping_add(1);
            state.running = false;
            state.skill_keys = Default::default();
            state.repeater_flag.store(false, Ordering::Release);
            state.repeater_gen.fetch_add(1, Ordering::AcqRel);
            state.independent_repeats.clear();
            state.physical_repeaters.clear();
            state.late.stop(reset);
            if reset {
                self.chat_box.close();
                state.definition = None;
                state.cooldowns.clear();
                state.emulated.clear();
                state.last_cast = Arc::new(AtomicU32::new(0));
            }
            let timers = state.timers.drain().collect::<Vec<_>>();
            (state.input.take(), timers)
        };
        for timer in timers {
            self.runtime.clone().cancel_timer(timer);
        }
        if let Some(input) = input {
            input.close();
        }
    }
    fn start_input(&self) -> Result<()> {
        let (needs, toggle, mouse, alt) = {
            let state = self.state.lock().unwrap();
            if state.reloading || state.running || !state.enabled {
                return Ok(());
            }
            let Some(definition) = &state.definition else {
                return Ok(());
            };
            (
                definition.use_input
                    || !definition.repeaters.is_empty()
                    || !definition.hotkeys.is_empty()
                    || toolbox_plugin::settings::truthy(&self.config["repeaterOnlyInCombat"]),
                definition.toggle.clone(),
                definition.uses_mouse(),
                definition.uses_alt(),
            )
        };
        let combat_only = toolbox_plugin::settings::truthy(&self.config["repeaterOnlyInCombat"]);
        let input = if needs {
            let input = if mouse { self.factory.open(self.pid, self.wake.clone())? } else { self.factory.open_keyboard(self.pid, self.wake.clone())? };
            input.wait_for_pointer(if combat_only {
                input::PointerKeys::Unless { chat: self.chat_box.flag(), alt_is_used: alt }
            } else {
                input::PointerKeys::Never
            });
            if self.toggle_key_active() {
                input.set_global_control(toggle);
            }
            Some(input)
        } else {
            None
        };
        let mut state = self.state.lock().unwrap();
        if !state.enabled || state.reloading {
            drop(state);
            if let Some(input) = input {
                input.close();
            }
            return Ok(());
        }
        state.hook_observes_chat = combat_only
            && input
                .as_ref()
                .is_some_and(|input| input.observe_chat(self.chat_box.clone()));
        state.input = input;
        state.running = true;
        state.repeater_enabled = if combat_only {
            self.model.me.in_combat()
        } else {
            !toolbox_plugin::settings::truthy(&self.config["repeaterStartSuspended"])
        };
        state
            .repeater_flag
            .store(state.repeater_enabled, Ordering::Release);
        state.repeater_gen.fetch_add(1, Ordering::AcqRel);
        Ok(())
    }
    fn select(&self) -> Option<String> {
        let me = self.model.me.snapshot();
        let name = me["name"].as_str()?;
        let server = self.model.me.server_id();
        let server = js_string(&server);
        let class = match me["class"].as_str()? {
            "warrior" => "Warrior",
            "lancer" => "Lancer",
            "slayer" => "Slayer",
            "berserker" => "Berserker",
            "sorcerer" => "Sorcerer",
            "archer" => "Archer",
            "priest" => "Priest",
            "elementalist" => "Mystic",
            "soulless" => "Reaper",
            "engineer" => "Gunner",
            "fighter" => "Brawler",
            "assassin" => "Ninja",
            "glaiver" => "Valkyrie",
            _ => return None,
        };
        for file in [
            format!("{name}-{server}.json"),
            format!("{name}.json"),
            format!("{class}.json"),
        ] {
            if Path::new(&file).components().count() == 1
                && self.root.join("macros").join(&file).is_file()
            {
                return Some(format!("macros/{file}"));
            }
        }
        None
    }
    pub fn load_if_enabled(self: &Arc<Self>) -> Result<()> {
        if !self.state.lock().unwrap().enabled {
            return Ok(());
        }
        self.load(None)
    }
    pub fn load(self: &Arc<Self>, file: Option<String>) -> Result<()> {
        self.stop(false);
        let Some(file) = file.or_else(|| self.select()) else {
            let mut state = self.state.lock().unwrap();
            state.file = None;
            state.definition = None;
            return Ok(());
        };
        anyhow::ensure!(
            Path::new(&file)
                .components()
                .all(|part| matches!(part, std::path::Component::Normal(_))),
            "Macro path must stay inside its module"
        );
        let value: Value = serde_json::from_slice(&std::fs::read(self.root.join(&file))?)?;
        {
            let mut state = self.state.lock().unwrap();
            state.file = Some(file);
            state.definition = None;
        }
        let macros = toolbox_plugin::settings::truthy(&value["enabled"]);
        let repeater = self.config["repeaterEnabled"] != false;
        if !macros && !repeater {
            return Ok(());
        }
        let mut definition = Definition::compile_with_actions(value, macros)?;
        if !macros && definition.repeaters.is_empty() {
            return Ok(());
        }
        // The master switch only controls held keys. Scripted keyRepeat actions are independent.
        if !repeater {
            definition.repeaters.clear();
        }
        let definition = Arc::new(definition);
        {
            let mut state = self.state.lock().unwrap();
            state.definition = Some(definition);
            state.compiled = true;
        }
        self.start_input()
    }
    fn timer(
        self: &Arc<Self>,
        delay: f64,
        interval: Option<u64>,
        callback: impl Fn(&Arc<Self>, &mut Dispatch, u64) -> Result<()> + Send + Sync + 'static,
    ) -> Result<u64> {
        let generation = self.state.lock().unwrap().generation;
        let weak = Arc::downgrade(self);
        let slot = Arc::new(std::sync::atomic::AtomicU64::new(0));
        let token = slot.clone();
        let timer = self.runtime.clone().timer(
            &self.owner,
            toolbox_plugin::js_number::timeout(delay),
            interval,
            move |_, dispatch, _| {
                if let Some(engine) = weak.upgrade() {
                    let id = token.load(Ordering::Acquire);
                    if interval.is_none() {
                        engine.state.lock().unwrap().timers.remove(&id);
                    }
                    let allowed = {
                        let state = engine.state.lock().unwrap();
                        state.generation == generation && state.enabled && state.running
                    };
                    if allowed {
                        callback(&engine, dispatch, id)?;
                    }
                }
                Ok(())
            },
        )?;
        slot.store(timer, Ordering::Release);
        self.state.lock().unwrap().timers.insert(timer);
        Ok(timer)
    }
    fn defer(
        self: &Arc<Self>,
        callback: impl Fn(&Arc<Self>, &mut Dispatch, u64) -> Result<()> + Send + Sync + 'static,
    ) -> Result<u64> {
        let generation = self.state.lock().unwrap().generation;
        let weak = Arc::downgrade(self);
        let slot = Arc::new(std::sync::atomic::AtomicU64::new(0));
        let token = slot.clone();
        let timer = self
            .runtime
            .clone()
            .defer(&self.owner, move |_, dispatch, _| {
                if let Some(engine) = weak.upgrade() {
                    let id = token.load(Ordering::Acquire);
                    engine.state.lock().unwrap().timers.remove(&id);
                    let allowed = {
                        let state = engine.state.lock().unwrap();
                        state.generation == generation && state.enabled && state.running
                    };
                    if allowed {
                        callback(&engine, dispatch, id)?;
                    }
                }
                Ok(())
            })?;
        slot.store(timer, Ordering::Release);
        self.state.lock().unwrap().timers.insert(timer);
        Ok(timer)
    }
    pub fn error(&self, error: anyhow::Error) {
        self.runtime.record_error(format!("Macro Maker: {error:#}"));
    }
    fn cancel(&self, timer: u64) {
        self.state.lock().unwrap().timers.remove(&timer);
        self.runtime.clone().cancel_timer(timer);
    }
    fn tap(self: &Arc<Self>, binding: Binding, hold: Value) -> Result<()> {
        let input = self.state.lock().unwrap().input.clone();
        let Some(input) = input else { return Ok(()) };
        if toolbox_plugin::settings::truthy(&hold) {
            input.send(&binding, Gesture::Down)?;
            let release = binding.clone();
            self.timer(num(Some(&hold)), None, move |engine, _, _| {
                if let Some(input) = engine.state.lock().unwrap().input.clone() {
                    input.send(&release, Gesture::Up)?;
                }
                Ok(())
            })?;
        } else {
            input.send(&binding, Gesture::Tap)?;
        }
        Ok(())
    }
    fn repeat(
        self: &Arc<Self>,
        binding: Binding,
        duration: Value,
        interval: Value,
        stop: Option<(u32, Arc<AtomicU32>)>,
        keep_alive: Option<Arc<dyn Fn() -> bool + Send + Sync>>,
    ) -> Result<()> {
        if !toolbox_plugin::settings::truthy(&duration) || !toolbox_plugin::settings::truthy(&interval) {
            return Ok(());
        }
        let input = self.state.lock().unwrap().input.clone();
        if let Some(input) = input {
            let runtime = self.runtime.clone();
            if input.start_repeat(input::RepeatRequest {
                binding: binding.clone(),
                duration: std::time::Duration::from_millis(toolbox_plugin::js_number::timeout(num(Some(&duration)))),
                interval: std::time::Duration::from_millis(toolbox_plugin::js_number::timeout(num(Some(&interval))).max(1)),
                press: std::time::Duration::ZERO,
                held: None,
                stop_on_cast: stop.clone(),
                keep_alive: keep_alive.clone(),
                pause: None,
                on_error: Arc::new(move |error| runtime.record_error(format!("Macro Maker: {error}"))),
            })? { return Ok(()); }
        }
        let timeout = Arc::new(std::sync::atomic::AtomicU64::new(0));
        let end = timeout.clone();
        let repeated = binding.clone();
        let condition = stop.clone();
        let alive_timer = keep_alive.clone();
        let timer = self.timer(
            num(Some(&interval)),
            Some(toolbox_plugin::js_number::timeout(num(Some(&interval)))),
            move |engine, _, timer| {
                if condition
                    .as_ref()
                    .is_some_and(|(skill, last)| last.load(Ordering::Acquire) != *skill)
                    || alive_timer.as_ref().is_some_and(|check| !check())
                {
                    engine.cancel(timer);
                    engine.cancel(end.load(Ordering::Acquire));
                    return Ok(());
                }
                engine.tap(repeated.clone(), Value::Null)
            },
        )?;
        let immediate = binding;
        self.defer(move |engine, _, _| {
            if stop
                .as_ref()
                .is_none_or(|(skill, last)| last.load(Ordering::Acquire) == *skill)
                && keep_alive.as_ref().is_none_or(|check| check())
            {
                engine.tap(immediate.clone(), Value::Null)?;
            }
            Ok(())
        })?;
        let finish = self.timer(num(Some(&duration)), None, move |engine, _, _| {
            engine.cancel(timer);
            Ok(())
        })?;
        timeout.store(finish, Ordering::Release);
        Ok(())
    }
    fn action(
        self: &Arc<Self>,
        action: &Value,
        trigger: Option<&Value>,
        trigger_key: Option<u16>,
        late: bool,
    ) -> Result<Option<late::Job>> {
        let aspd = self.library.player_number("aspd");
        let divisor = if action["fixedDelay"] == true {
            1.0
        } else {
            jsmax(
                aspd,
                trigger
                    .map(|trigger| num(trigger.get("speed")))
                    .unwrap_or(0.0),
            )
        };
        let delay = if toolbox_plugin::settings::truthy(&action["delay"]) {
            num(action.get("delay"))
        } else {
            0.0
        } / divisor;
        if let Some(trigger) = trigger {
            let sub = num(trigger["skill"].get("id")) % 100.0;
            let subs = late::subs(action);
            if !subs.is_empty() && !subs.contains(&sub) {
                return Ok(None);
            }
        }
        let state = self.state.lock().unwrap();
        let definition = state
            .definition
            .clone()
            .context("Macro definition is unavailable")?;
        let last = state.last_cast.clone();
        drop(state);
        let Some(binding) = definition.key_for(action)? else {
            return Ok(None);
        };
        let block = trigger.is_some() && self.is_block(&definition, action, &binding, delay);
        let late = late || block;
        if !late && !self.planned_conditions(action, delay)? {
            return Ok(None);
        }
        let action = action.clone();
        let kind = action["action"]
            .as_str()
            .context("Macro action type is missing")?
            .to_lowercase();
        let stop = toolbox_plugin::settings::truthy(&action["stopOnNextCast"]).then(|| {
            let base = trigger.map_or_else(
                || last.load(Ordering::Acquire),
                |event| (num(event["skill"].get("id")) / 10000.0).floor() as u32,
            );
            (base, last)
        });
        let keep_alive = if toolbox_plugin::settings::truthy(&action["stopOnRelease"]) {
            let key_code = trigger_key.unwrap_or(binding.key.code);
            let input = self.state.lock().unwrap().input.clone();
            let model = self.model.clone();
            let required = parsed_ids(action.get("enableIfAbnormality"));
            let forbidden = parsed_ids(action.get("disableIfAbnormality"));
            let required_combat = action["inCombat"].as_bool();
            Some(Arc::new(move || {
                let Some(input) = &input else {
                    return false;
                };
                input.physical_down(key_code)
                    && input.focused()
                    && required_combat.is_none_or(|want| model.me.in_combat() == want)
                    && required
                        .iter()
                        .all(|&id| model.me.abnormality(id).is_some_and(|(_, rem)| rem > 0))
                    && forbidden
                        .iter()
                        .all(|&id| model.me.abnormality(id).is_none_or(|(_, rem)| rem == 0))
            }) as Arc<dyn Fn() -> bool + Send + Sync>)
        } else {
            None
        };
        match kind.as_str() {
            "keytap" | "keyrepeat" if late => {
                return Ok(Some(self.late_job(action, binding, delay, trigger.is_some(), block, stop, keep_alive)));
            }
            "keytap" => {
                self.timer(delay, None, move |engine, _, _| {
                    if stop.as_ref().is_some_and(|(base, last)| last.load(Ordering::Acquire) != *base) {
                        return Ok(());
                    }
                    engine.tap(binding.clone(), action["holdDuration"].clone())
                })?;
            }
            "keyrepeat" => {
                if keep_alive.is_some()
                    && (!toolbox_plugin::settings::truthy(&action["delay"]) || delay <= 0.0)
                {
                    self.repeat(
                        binding,
                        action["duration"].clone(),
                        action["interval"].clone(),
                        stop,
                        keep_alive,
                    )?;
                } else {
                    self.timer(delay, None, move |engine, _, _| {
                        engine.repeat(
                            binding.clone(),
                            action["duration"].clone(),
                            action["interval"].clone(),
                            stop.clone(),
                            keep_alive.clone(),
                        )
                    })?;
                }
            }
            _ => self
                .chat
                .log(&format!("Unknown action {}", js_string(&action["action"]))),
        }
        Ok(None)
    }
    /// Whether the conditions of an action will be true after its delay, as far as is known now.
    fn planned_conditions(&self, action: &Value, delay: f64) -> Result<bool> {
        let now = (self.clock)();
        let state = self.state.lock().unwrap();
        for (key, require) in [
            ("enableIfSkillCooldown", true),
            ("disableIfSkillCooldown", false),
        ] {
            if !toolbox_plugin::settings::truthy(&action[key]) {
                continue;
            }
            for skill in parsed_ids(action.get(key)) {
                let active = state
                    .cooldowns
                    .get(&skill)
                    .is_some_and(|(start, cooldown)| {
                        (now as f64 - *start as f64) < *cooldown - delay
                    });
                if active != require {
                    return Ok(false);
                }
            }
        }
        for (key, require) in [
            ("enableIfAbnormality", true),
            ("disableIfAbnormality", false),
        ] {
            if !toolbox_plugin::settings::truthy(&action[key]) {
                continue;
            }
            for id in parsed_ids(action.get(key)) {
                let remaining = self
                    .model
                    .me
                    .abnormality(id)
                    .map(|(_, remaining)| remaining as f64);
                if require {
                    if remaining.is_none_or(|remaining| remaining < delay) {
                        return Ok(false);
                    }
                } else if remaining.is_some_and(|remaining| remaining >= delay) {
                    return Ok(false);
                }
            }
        }
        if let Some(combat) = action["inCombat"].as_bool() {
            if combat != self.model.me.in_combat() {
                return Ok(false);
            }
        }
        Ok(true)
    }
    /// Starts the actions of a key or a cast. True if the cast has to be watched for them.
    fn run(self: &Arc<Self>, actions: &[Value], trigger: Option<&Value>, key: Option<u16>) -> Result<bool> {
        let late = actions.iter().any(late::needed);
        let mut jobs = Vec::new();
        for action in actions {
            jobs.extend(self.action(action, trigger, key, late)?);
        }
        let any = !jobs.is_empty();
        self.plan(jobs)?;
        Ok(any)
    }
    pub fn stage(
        self: &Arc<Self>,
        dispatch: &mut Dispatch,
        event: Value,
        fake: bool,
    ) -> Result<()> {
        if !event["gameId"]
            .as_u64()
            .is_some_and(|id| self.model.me.is(id))
        {
            return Ok(());
        }
        let skill = num(event["skill"].get("id")) as u32;
        // Ping Remover's block cancels are not casts either. The player's own block is
        // already known from its predicted stage.
        if !fake && skill / 10000 == 2 && self.lancer_blocks_predicted.load(Ordering::Acquire) {
            return Ok(());
        }
        if !fake && event["stage"] == 0 && self.cast_confirmed(skill, &event)? {
            return Ok(());
        }
        let actions = {
            let mut state = self.state.lock().unwrap();
            if let Some(chosen) = state.emulated.get(&skill) {
                if *chosen != fake {
                    return Ok(());
                }
            } else {
                state.emulated.insert(skill, fake);
            }
            if state.debug && event["stage"] == 0 {
                let elapsed = state
                    .last_time
                    .zip(state.last_speed)
                    .map(|(time, speed)| (((self.clock)() as f64 - time as f64) * speed).ceil())
                    .unwrap_or(f64::NAN);
                let message = format!(
                    "skillId: {} subId: {} ({}ms)",
                    skill / 10000,
                    skill % 100,
                    toolbox_plugin::js_number::display(elapsed)
                );
                state.last_time = Some((self.clock)());
                state.last_speed = Some(jsmax(
                    self.library.player_number("aspd"),
                    num(event.get("speed")),
                ));
                drop(state);
                self.message(dispatch, &message)?;
                state = self.state.lock().unwrap();
            }
            if !state.enabled || !state.running || event["stage"] != 0 {
                return Ok(());
            }
            state.last_cast.store(skill / 10000, Ordering::Release);
            state
                .definition
                .as_ref()
                .and_then(|definition| definition.skills.get(&(skill / 10000).to_string()).cloned())
                .unwrap_or_default()
        };
        self.cast_started(skill, event["id"].as_u64().unwrap_or(0), fake);
        if self.run(&actions, Some(&event), None)? {
            self.cast_used();
            if !fake {
                self.correct_blocks(skill, &event)?;
            }
        }
        Ok(())
    }
    pub(super) fn is_me(&self, id: u64) -> bool {
        self.model.me.is(id)
    }
    pub fn cooldown_values(&self, skill_id: u32, cooldown: f64) {
        self.state
            .lock()
            .unwrap()
            .cooldowns
            .insert(skill_id / 10000, ((self.clock)(), cooldown));
    }
    pub fn cooldown(&self, event: &Value) {
        let skill = num(event["skill"].get("id")) as u32;
        self.cooldown_values(skill, num(event.get("cooldown")));
    }
    pub fn abnormal(&self, dispatch: &mut Dispatch, event: &Value) -> Result<()> {
        if !self.state.lock().unwrap().abnormal_debug
            || !event["target"]
                .as_u64()
                .is_some_and(|id| self.model.me.is(id))
        {
            return Ok(());
        }
        let id = event["id"].as_u64().unwrap_or(0) as u32;
        if let Some((abnormality, _)) = self.model.me.abnormality(id) {
            let data = self.model.me.data().get("abnormalities", u64::from(id));
            if let Some(data) = data {
                let data = data.lock().unwrap();
                self.message(
                    dispatch,
                    &format!(
                        "{} (ID: {} duration: {})",
                        data["name"]
                            .as_str()
                            .filter(|name| !name.is_empty())
                            .unwrap_or("Unnamed"),
                        abnormality.id,
                        data.get("time")
                            .map(js_string)
                            .unwrap_or_else(|| "undefined".into())
                    ),
                )?;
            }
        }
        Ok(())
    }
    pub fn combat(self: &Arc<Self>, enabled: bool) -> Result<()> {
        let held = {
            let mut state = self.state.lock().unwrap();
            if !state.running {
                return Ok(());
            }
            state.repeater_enabled = enabled;
            state.repeater_flag.store(enabled, Ordering::Release);
            if !enabled {
                state.repeater_gen.fetch_add(1, Ordering::AcqRel);
                return Ok(());
            }
            // Keys that are already held as the fight starts. Windows stops repeating
            // a held key once another one is pressed, so don't wait for that.
            let (Some(definition), Some(input)) = (&state.definition, &state.input) else {
                return Ok(());
            };
            if !input.focused() {
                return Ok(());
            }
            let down = |keys: [u16; 3]| keys.into_iter().any(|key| input.physical_down(key));
            let mut modifiers = 0;
            for (keys, flag) in [
                ([16, 160, 161], input::SHIFT),
                ([17, 162, 163], input::CTRL),
                ([18, 164, 165], input::ALT),
            ] {
                if down(keys) {
                    modifiers |= flag;
                }
            }
            definition
                .repeaters
                .iter()
                .filter(|binding| {
                    binding.modifiers == modifiers
                        && input.physical_down(binding.key.code)
                        && !state.physical_repeaters.contains_key(&binding.source_name())
                })
                .cloned()
                .collect::<Vec<_>>()
        };
        self.start_repeaters(held, true)
    }
    fn pause_repeater_in_chat(&self) -> bool {
        toolbox_plugin::settings::truthy(&self.config["repeaterOnlyInCombat"])
    }
    fn toggle_key_active(&self) -> bool {
        self.config["repeaterEnabled"] != false
            && self.config["toggleRepeaterKeyEnabled"] != false
            && !toolbox_plugin::settings::truthy(&self.config["repeaterOnlyInCombat"])
    }
    fn input_event(self: &Arc<Self>, event: &Event) -> Result<()> {
        let (actions, repeaters) = {
            let mut state = self.state.lock().unwrap();
            if !state.enabled || !state.running {
                return Ok(());
            }
            let definition = state
                .definition
                .clone()
                .context("Missing active macro definition")?;
            if self.pause_repeater_in_chat() && !state.hook_observes_chat {
                self.chat_box.key(event);
            }
            if event.down && self.toggle_key_active() && definition.toggle.matches(event)
            {
                if event.repeat {
                    return Ok(());
                }
                state.repeater_enabled = !state.repeater_enabled;
                state
                    .repeater_flag
                    .store(state.repeater_enabled, Ordering::Release);
                if !state.repeater_enabled {
                    state.repeater_gen.fetch_add(1, Ordering::AcqRel);
                }
                let cancelled = if !state.repeater_enabled {
                    state
                        .physical_repeaters
                        .drain()
                        .map(|(_, timer)| timer)
                        .collect::<Vec<_>>()
                } else {
                    vec![]
                };
                for timer in &cancelled {
                    state.timers.remove(timer);
                }
                drop(state);
                for timer in cancelled {
                    self.runtime.clone().cancel_timer(timer);
                }
                return Ok(());
            }
            if !event.focused || !event.down {
                return Ok(());
            }
            let actions = definition
                .bindings
                .iter()
                .filter(|(_, binding)| binding.matches(event))
                .flat_map(|(name, _)| definition.hotkeys.get(name).cloned().unwrap_or_default())
                .collect::<Vec<_>>();
            let repeaters = if state.repeater_enabled {
                definition
                    .repeaters
                    .iter()
                    .filter(|binding| {
                        binding.matches(event)
                            && !state
                                .physical_repeaters
                                .contains_key(&binding.source_name())
                    })
                    .cloned()
                    .collect::<Vec<_>>()
            } else {
                vec![]
            };
            (actions, repeaters)
        };
        let actions: Vec<_> = actions.into_iter().filter(|action| !(event.repeat && toolbox_plugin::settings::truthy(&action["stopOnRelease"]))).collect();
        self.run(&actions, None, Some(event.code))?;
        self.start_repeaters(repeaters, event.repeat)
    }
    /// `held` keys were pressed earlier, so they may be repeating already.
    fn start_repeaters(self: &Arc<Self>, repeaters: Vec<Binding>, held: bool) -> Result<()> {
        for binding in repeaters {
            let key = binding.source_name();
            let (input, flag, gen_counter, expected_gen, running, (target, pause)) = {
                let state = self.state.lock().unwrap();
                let options = state.definition.as_ref().and_then(|definition| definition.repeat_as.get(&key));
                (
                    state.input.clone(),
                    state.repeater_flag.clone(),
                    state.repeater_gen.clone(),
                    state.repeater_gen.load(Ordering::Acquire),
                    state.independent_repeats.get(&key).is_some_and(|job| job.strong_count() > 0),
                    options.cloned().unwrap_or_else(|| (binding.clone(), 0)),
                )
            };
            // One that a finished fight ended is started again while its key is held.
            if held && running {
                continue;
            }
            let is_mouse = |key: &Binding| key.key.code < 8;
            // Clicking types nothing into the chat box.
            let waits_for_chat = self.pause_repeater_in_chat() && !is_mouse(&binding);
            if let Some(input) = input {
                let check_input = input.clone();
                let worker_generation = gen_counter.clone();
                let key_code = binding.key.code;
                let runtime = self.runtime.clone();
                // Dropped with the request, once the repeater has ended.
                let alive = Arc::new(());
                let job = Arc::downgrade(&alive);
                if input.start_repeat(input::RepeatRequest {
                    binding: target.clone(),
                    duration: std::time::Duration::from_secs(3600),
                    interval: std::time::Duration::from_millis(REPEAT_MS + pause),
                    press: std::time::Duration::from_millis(if is_mouse(&target) { REPEAT_MS } else { 0 }),
                    held: Some(binding.clone()),
                    stop_on_cast: None,
                    pause: waits_for_chat.then(|| self.chat_box.flag()),
                    keep_alive: Some(Arc::new(move || {
                        let _ = &alive;
                        flag.load(Ordering::Acquire)
                            && worker_generation.load(Ordering::Acquire) == expected_gen
                            && check_input.physical_down(key_code)
                            && check_input.focused()
                    })),
                    on_error: Arc::new(move |error| {
                        runtime.record_error(format!("Macro Maker: {error}"))
                    }),
                })? {
                    self.state.lock().unwrap().independent_repeats.insert(key, job);
                    continue;
                }
            }
            let (held, repeated) = (binding.key.code, target.clone());
            let name = key.clone();
            let timer = self.timer((REPEAT_MS + pause) as f64, Some(REPEAT_MS + pause), move |engine, _, timer| {
                let input = engine.state.lock().unwrap().input.clone();
                let Some(input) = input else {
                    engine.cancel(timer);
                    return Ok(());
                };
                if gen_counter.load(Ordering::Acquire) != expected_gen
                    || !engine.state.lock().unwrap().repeater_enabled
                    || !input.physical_down(held)
                    || !input.focused()
                {
                    engine.cancel(timer);
                    engine
                        .state
                        .lock()
                        .unwrap()
                        .physical_repeaters
                        .remove(&name);
                    return Ok(());
                }
                if !waits_for_chat || !engine.chat_box.is_open() {
                    input.send(&repeated, Gesture::Tap)?;
                }
                Ok(())
            })?;
            self.state
                .lock()
                .unwrap()
                .physical_repeaters
                .insert(key, timer);
            let input = self.state.lock().unwrap().input.clone();
            if let Some(input) =
                input.filter(|_| !waits_for_chat || !self.chat_box.is_open())
            {
                input.send(&target, Gesture::Tap)?;
            }
        }
        Ok(())
    }
    pub fn poll(self: &Arc<Self>, dispatch: &mut Dispatch) -> Result<()> {
        let input = self.state.lock().unwrap().input.clone();
        if let Some(input) = input {
            let events = input.poll_timed();
            if events.is_empty() {
                return Ok(());
            }
            let listening = self.runtime.has_listeners(skill_keys::EVENT);
            let focused = listening && input.focused();
            for (at, event) in events {
                let key = {
                    let mut state = self.state.lock().unwrap();
                    let active = focused && state.running && state.enabled;
                    let State {
                        definition,
                        skill_keys,
                        ..
                    } = &mut *state;
                    skill_keys.observe(definition.as_deref(), &event, at, active)
                };
                if let Some(key) = key {
                    self.runtime
                        .clone()
                        .emit(dispatch, skill_keys::EVENT, &key);
                }
                self.input_event(&event)?;
            }
        }
        Ok(())
    }
    pub fn command(self: &Arc<Self>, dispatch: &mut Dispatch, args: &[String]) -> Result<()> {
        if args
            .first()
            .is_some_and(|value| value.eq_ignore_ascii_case("debug"))
        {
            let kind = args.get(1);
            if kind.is_none_or(String::is_empty) {
                let enabled = {
                    let mut state = self.state.lock().unwrap();
                    state.debug = !state.debug;
                    state.debug
                };
                self.message(
                    dispatch,
                    &format!(
                        "Debug mode is now {}abled.",
                        if enabled { "en" } else { "dis" }
                    ),
                )?;
            } else if kind.is_some_and(|kind| kind.eq_ignore_ascii_case("abnormal")) {
                let enabled = {
                    let mut state = self.state.lock().unwrap();
                    state.abnormal_debug = !state.abnormal_debug;
                    state.abnormal_debug
                };
                self.abnormal_debug_flag.store(enabled, Ordering::Release);
                self.message(
                    dispatch,
                    &format!(
                        "Abnormal debug is now {}abled.",
                        if enabled { "en" } else { "dis" }
                    ),
                )?;
            } else {
                self.message(dispatch, &format!("Unknown debug type {}.", kind.unwrap()))?;
            }
        } else {
            let enabled = !self.state.lock().unwrap().enabled;
            let path = self.root.join("config.json");
            let mut saved: Value = serde_json::from_slice(&std::fs::read(&path)?)?;
            anyhow::ensure!(saved.is_object(), "Invalid Macro Maker settings");
            saved["enabled"] = json!(enabled);
            toolbox_plugin::desktop::write_json(&path, &saved)?;
            self.state.lock().unwrap().enabled = enabled;
            if enabled {
                if self.state.lock().unwrap().compiled {
                    self.start_input()?;
                } else {
                    self.load(None)?;
                }
            } else {
                self.stop(false);
            }
            self.message(
                dispatch,
                &format!(
                    "Macros are now {}abled.",
                    if enabled { "en" } else { "dis" }
                ),
            )?;
        }
        Ok(())
    }
    pub fn before_reload(&self, dispatch: &mut Dispatch) -> Result<()> {
        self.state.lock().unwrap().reloading = true;
        self.message(
            dispatch,
            "Reloading and recompiling macros. Please wait until it's finished reloading.",
        )
    }
    pub fn save_state(&self) -> Value {
        json!({"macroFile":self.state.lock().unwrap().file,"blast":self.priest.lock().unwrap().learned})
    }
    pub fn restore_state(&self, value: Value) {
        self.priest.lock().unwrap().learned = value["blast"].as_u64().map(|id| id as u32);
        self.state.lock().unwrap().pending_restore = value["macroFile"].as_str().map(str::to_owned);
    }
    pub fn after_reload(self: &Arc<Self>, dispatch: &mut Dispatch) -> Result<()> {
        let file = self.state.lock().unwrap().pending_restore.take();
        let message = if self.load(file).is_ok() {
            "Finished reloading."
        } else {
            "Failed to compile macro while reloading."
        };
        let weak = Arc::downgrade(self);
        self.runtime
            .clone()
            .timer(&self.owner, 0, None, move |_, dispatch, _| {
                if let Some(engine) = weak.upgrade() {
                    engine.message(dispatch, message)?;
                }
                Ok(())
            })?;
        let _ = dispatch;
        Ok(())
    }
    pub fn initial_load(self: &Arc<Self>) -> Result<()> {
        if self.game.state() == toolbox_plugin::game::State::Ingame
            && self.state.lock().unwrap().file.is_none()
        {
            self.load(None)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use toolbox_native::{
        chat::Chat,
        client_data::ClientData,
        game::GameState,
        game_model::Model,
        library_state::Library,
        plugins::host,
        ports::Services,
        query::Broker,
        runtime::{Runtime, Scope},
        session::ClientServices,
        settings::{Bank, Settings},
    };
    use toolbox_input::{Factory, RepeatRequest};
    use toolbox_core::{Dispatch, PaddingTable, ProtocolCatalog};

    struct FakeSession {
        down: Mutex<HashSet<u16>>,
        taps: Mutex<Vec<String>>,
        repeats: Mutex<Vec<RepeatRequest>>,
        use_native_repeat: bool,
        observes_chat: AtomicBool,
        pointer: Mutex<Option<input::PointerKeys>>,
        keyboard_only: AtomicBool,
    }
    impl FakeSession {
        fn new(use_native_repeat: bool) -> Arc<Self> {
            Arc::new(Self {
                down: Mutex::new(HashSet::default()),
                taps: Mutex::new(Vec::new()),
                repeats: Mutex::new(Vec::new()),
                use_native_repeat,
                observes_chat: AtomicBool::new(false),
                pointer: Mutex::new(None),
                keyboard_only: AtomicBool::new(false),
            })
        }
    }
    impl Session for FakeSession {
        fn poll(&self) -> Vec<Event> {
            vec![]
        }
        fn send(&self, binding: &Binding, gesture: Gesture) -> Result<bool> {
            if gesture == Gesture::Tap {
                self.taps.lock().unwrap().push(binding.name.clone());
            }
            Ok(true)
        }
        fn physical_down(&self, key: u16) -> bool {
            self.down.lock().unwrap().contains(&key)
        }
        fn focused(&self) -> bool {
            true
        }
        fn wait_for_pointer(&self, keys: input::PointerKeys) {
            *self.pointer.lock().unwrap() = Some(keys);
        }
        fn observe_chat(&self, _chat: Arc<input::ChatBox>) -> bool {
            self.observes_chat.store(true, Ordering::Release);
            false
        }
        fn start_repeat(&self, request: RepeatRequest) -> Result<bool> {
            if !self.use_native_repeat {
                return Ok(false);
            }
            self.repeats.lock().unwrap().push(request);
            Ok(true)
        }
        fn close(&self) {}
    }
    struct FakeFactory(Arc<FakeSession>);
    impl Factory for FakeFactory {
        fn open(&self, _pid: u32, _wake: WakeSlot) -> Result<Arc<dyn Session>> {
            self.0.keyboard_only.store(false, Ordering::Release);
            Ok(self.0.clone())
        }
        fn open_keyboard(&self, _pid: u32, _wake: WakeSlot) -> Result<Arc<dyn Session>> {
            self.0.keyboard_only.store(true, Ordering::Release);
            Ok(self.0.clone())
        }
    }

    fn setup(config: Value, use_native_repeat: bool) -> (tempfile::TempDir, Arc<Engine>, Arc<FakeSession>) {
        let dir = tempfile::tempdir().unwrap();
        let macros = dir.path().join("macros");
        std::fs::create_dir_all(&macros).unwrap();
        std::fs::write(
            macros.join("Warrior.json"),
            serde_json::to_vec(&json!({
                "enabled": true,
                "toggleRepeaterKey": "down",
                "skills": { "1": { "enabled": true, "key": "1", "repeater": true } }
            }))
            .unwrap(),
        )
        .unwrap();
        let data_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../release/data");
        let catalog = Arc::new(ProtocolCatalog::load(&data_dir, "pc", 100).unwrap());
        let mut dispatch = Dispatch::new(
            catalog,
            Arc::new(PaddingTable::default()),
            376012,
            100,
            2,
            "pc",
            false,
        );
        let clock_val = Arc::new(AtomicU64::new(0));
        let clock: Millis = Arc::new(move || clock_val.load(Ordering::Acquire));
        let mut runtime = Runtime::default();
        runtime.set_clock(clock.clone());
        let owner = runtime.load("macro-maker", Scope::Network(1)).unwrap();
        let model_owner = runtime.load("tera-game-state", Scope::Network(1)).unwrap();
        let lib_owner = runtime.load("library", Scope::Network(1)).unwrap();
        let broker = Broker::new(Arc::new(|_, _, _| Ok(())), Arc::new(|| 0));
        let client_data = ClientData::start(1, 100, broker.clone()).unwrap();
        let model = Model::install(
            client_data.clone(),
            &mut runtime,
            &model_owner,
            &mut dispatch,
            clock.clone(),
        )
        .unwrap();
        let library = Library::install(&mut runtime, &lib_owner, &mut dispatch, clock.clone()).unwrap();
        let cmd_settings = Settings::load(&dir.path().join("command.json"), "command").unwrap();
        let chat = Chat::install(&mut runtime, &mut dispatch, cmd_settings, "eme", "live").unwrap();
        let session = FakeSession::new(use_native_repeat);
        let bank = Bank::new(dir.path());
        let random: toolbox_native::random::Random = Arc::new(|| 0.0);
        let services = Services {
            lancer_blocks_predicted: Default::default(),
            shared: Default::default(),
            wake: Default::default(),
            ping: Arc::new(Mutex::new(None)),
            tcp_stats: Arc::new(Mutex::new(toolbox_native::tcp_stats::Sampler::default())),
            library: Arc::new(Mutex::new(Some(library.clone()))),
            publisher: "eme".into(),
            game: Arc::new(GameState::default()),
            model: Some(model.clone()),
            client: Some(ClientServices {
                shared: None,
                game_pid: 1,
                input: Some(Arc::new(FakeFactory(session.clone()))),
                web: None,
                external: None,
                client_id: 1,
                server_id: json!(1),
                server_name: "Asura".into(),
                language: "en".into(),
                queries: broker,
                data: Some(client_data),
                settings: bank.clone(),
                random: random.clone(),
            }),
            settings: bank,
            random,
            labels: std::collections::HashMap::new(),
            reloadable: std::collections::HashSet::new(),
            ping_cache: Default::default(),
        };
        let engine = Engine::new(
            dir.path(),
            config,
            host::runtime(&runtime),
            owner,
            clock,
            host::game_model(&model),
            library,
            chat,
            &host::services("macro-maker", &services),
        );
        engine.load(Some("macros/Warrior.json".into())).unwrap();
        (dir, engine, session)
    }

    fn press(engine: &Arc<Engine>, session: &Arc<FakeSession>, key: &str) {
        let binding = Binding::parse(key).unwrap();
        session.down.lock().unwrap().insert(binding.key.code);
        engine
            .input_event(&Event {
                code: binding.key.code,
                down: true,
                modifiers: 0,
                focused: true,
                repeat: false,
            })
            .unwrap();
    }

    fn release(engine: &Arc<Engine>, session: &Arc<FakeSession>, key: &str) {
        let binding = Binding::parse(key).unwrap();
        session.down.lock().unwrap().remove(&binding.key.code);
        engine
            .input_event(&Event {
                code: binding.key.code,
                down: false,
                modifiers: 0,
                focused: true,
                repeat: false,
            })
            .unwrap();
    }

    #[test]
    fn the_mouse_is_only_watched_for_macros_with_a_mouse_button() {
        let config = json!({"enabled": true, "repeaterEnabled": true, "repeaterOnlyInCombat": true});
        let (dir, engine, session) = setup(config, true);
        let skill = |skill: Value| json!({"enabled": true, "skills": {"1": skill}});
        let tap = |key: &str| json!([{"action": "keyTap", "key": key}]);
        for (profile, keyboard_only, alt) in [
            (skill(json!({"enabled": true, "key": "q", "repeater": true})), true, false),
            (skill(json!({"enabled": true, "key": "alt+q", "onPress": tap("f2")})), true, true),
            (skill(json!({"enabled": false, "key": "right-click", "repeater": true})), true, false),
            (skill(json!({"enabled": true, "key": "XButton1", "repeater": true})), false, false),
            (skill(json!({"enabled": true, "key": "q", "repeater": {"key": "left-click"}})), false, false),
            (skill(json!({"enabled": true, "key": "q", "onCast": tap("middle-click")})), false, false),
            (json!({"enabled": true, "hotkeys": {"wheelup": {"enabled": true, "onPress": tap("q")}}}), false, false),
            (json!({"enabled": true, "toggleRepeaterKey": "XButton2", "skills": {"1": {"enabled": true, "key": "q", "repeater": true}}}), false, false),
        ] {
            std::fs::write(dir.path().join("macros/Warrior.json"), serde_json::to_vec(&profile).unwrap()).unwrap();
            *session.pointer.lock().unwrap() = None;
            engine.load(Some("macros/Warrior.json".into())).unwrap();
            assert_eq!(session.keyboard_only.load(Ordering::Acquire), keyboard_only, "{profile}");
            let rule = session.pointer.lock().unwrap().take();
            assert!(matches!(rule, Some(input::PointerKeys::Unless { alt_is_used, .. }) if alt_is_used == alt), "{profile}");
        }
        // With the toggle key people try a repeated key in the chat box, so keys never wait.
        let (_dir, _engine, session) = setup(json!({"enabled": true, "repeaterEnabled": true}), true);
        assert!(matches!(*session.pointer.lock().unwrap(), Some(input::PointerKeys::Never)));
    }
    #[test]
    fn combat_mode_pauses_repeater_when_chat_opens() {
        let config = json!({
            "enabled": true,
            "repeaterEnabled": true,
            "repeaterOnlyInCombat": true,
            "toggleRepeaterKeyEnabled": false,
            "repeaterStartSuspended": false
        });
        let (_dir, engine, session) = setup(config.clone(), true);
        assert!(session.observes_chat.load(Ordering::Acquire));
        engine.combat(true).unwrap();
        press(&engine, &session, "enter");
        release(&engine, &session, "enter");
        press(&engine, &session, "1");
        let repeats = session.repeats.lock().unwrap();
        assert_eq!(repeats.len(), 1);
        let pause = repeats[0].pause.as_ref().expect("combat mode must pause on chat");
        assert!(pause.load(Ordering::Acquire), "chat is open after Enter");
        assert_eq!(repeats[0].held, Some(Binding::parse("1").unwrap()));
        drop(repeats);
        // What a macro presses shows in the chat box too.
        let Some(input::PointerKeys::Unless { chat, .. }) = session.pointer.lock().unwrap().clone() else { panic!() };
        assert!(chat.load(Ordering::Acquire));
        press(&engine, &session, "enter");
        release(&engine, &session, "enter");
        assert!(!session.repeats.lock().unwrap()[0]
            .pause
            .as_ref()
            .unwrap()
            .load(Ordering::Acquire));

        // Fallback timer path also suppresses immediate taps while chat is open.
        let (_dir2, engine2, session2) = setup(config, false);
        engine2.combat(true).unwrap();
        press(&engine2, &session2, "enter");
        release(&engine2, &session2, "enter");
        press(&engine2, &session2, "1");
        assert!(session2.taps.lock().unwrap().is_empty());
        release(&engine2, &session2, "1");
    }

    #[test]
    fn toggle_key_mode_repeats_even_when_chat_is_open() {
        let config = json!({
            "enabled": true,
            "repeaterEnabled": true,
            "repeaterOnlyInCombat": false,
            "toggleRepeaterKeyEnabled": true,
            "repeaterStartSuspended": true
        });
        let (_dir, engine, session) = setup(config.clone(), true);
        assert!(!session.observes_chat.load(Ordering::Acquire));
        // Toggle repeater on, open chat with Enter, hold 1 -> no chat pause attached.
        press(&engine, &session, "down");
        release(&engine, &session, "down");
        press(&engine, &session, "enter");
        release(&engine, &session, "enter");
        press(&engine, &session, "1");
        let repeats = session.repeats.lock().unwrap();
        assert_eq!(repeats.len(), 1);
        assert!(repeats[0].pause.is_none(), "toggle-key mode must not pause in chat");

        // Fallback timer path sends immediate tap even after Enter.
        let (_dir2, engine2, session2) = setup(config, false);
        press(&engine2, &session2, "down");
        release(&engine2, &session2, "down");
        press(&engine2, &session2, "enter");
        release(&engine2, &session2, "enter");
        press(&engine2, &session2, "1");
        assert_eq!(session2.taps.lock().unwrap().as_slice(), &["1"]);
        release(&engine2, &session2, "1");
    }
}
