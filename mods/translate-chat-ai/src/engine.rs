//! The part in the game: catches chat messages, puts them in line and shows what comes back.
use crate::{
    cache::{self, Cache},
    context::Context,
    providers::Before,
    queue::{Next, Queue, Worker},
    services::Way,
    text::{self, say},
    translate::{From, Outcome, Service, Task, Translated},
    web::{Failure, Internet, Kind, Log, Web},
    AUTO, ID,
};
use anyhow::{Context as _, Result};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, HashMap},
    path::Path,
    sync::{Arc, Mutex, MutexGuard},
};
use toolbox_plugin::{
    api::Desk,
    chat::Chat,
    game_model::Model,
    ports::{Millis, Port, Services},
    runtime::{Owner, Runtime},
    settings::Settings,
    Dispatch, FieldValue, HookOptions, Name,
};

type Event = BTreeMap<Name, FieldValue>;
/// Your private channels come after this many other ones.
const PRIVATE: u64 = 11;
/// Toolbox itself is on the last of them.
const TOOLBOX: u64 = 7;

/// One of your private channels, as it was when a message went there.
#[derive(Clone, Copy, PartialEq)]
struct Slot {
    number: u64,
    channel: Option<u64>,
    /// Counts how often another channel took its place.
    changes: u64,
}
struct Message {
    packet: &'static str,
    version: u32,
    event: Event,
    text: String,
    sending: bool,
    /// Goes out as it is.
    direct: bool,
    /// Where earlier messages of its channel are. Nothing if the channel isn't known.
    context: Option<String>,
    slot: Option<Slot>,
    sender: String,
    /// How many earlier messages the services got.
    seen: usize,
    task: Task,
}
#[derive(Default)]
struct State {
    queue: Queue<Message>,
    context: Context,
    /// Your private channels by their number, and how often each changed.
    channels: HashMap<u64, u64>,
    changes: HashMap<u64, u64>,
    /// How the last message went, each way.
    last: [Value; 2],
    log: bool,
    /// The settings that the rest already knows.
    revision: Option<u64>,
    /// The channel and page of earlier messages that the settings page looks at.
    watched: Option<(Option<String>, usize)>,
    answer: Value,
}
struct Translator {
    state: Mutex<State>,
    settings: Arc<Settings>,
    cache: Arc<Cache>,
    worker: Mutex<Option<Worker>>,
    model: Arc<Model>,
    chat: Arc<Chat>,
    prefix: String,
    /// Whether the game can only show plain letters.
    plain: bool,
    desk: Arc<dyn Desk>,
}
fn text_of<'a>(event: &'a Event, key: &str) -> &'a str {
    match event.get(key) {
        Some(FieldValue::String(text)) => text,
        _ => "",
    }
}
fn number(event: &Event, key: &str) -> Option<u64> {
    event.get(key).and_then(|value| match value {
        FieldValue::Int32(number) => Some(*number as u32 as u64),
        other => other.as_u64(),
    })
}
fn or<'a>(text: &'a str, otherwise: &'a str) -> &'a str {
    if text.is_empty() { otherwise } else { text }
}
fn with_message(event: &Event, message: String) -> Event {
    let mut event = event.clone();
    event.insert("message".into(), FieldValue::String(message));
    event
}

impl Translator {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap()
    }
    fn say(&self, key: &str, blanks: &[&str]) -> String {
        let data = self.settings.data_shared();
        say(data["interfaceLanguage"].as_str().unwrap_or_default(), key, blanks)
    }
    fn tell(&self, dispatch: &mut Dispatch, message: &str) {
        if let Err(error) = self.chat.message(dispatch, Some(&self.prefix), message) {
            self.chat.log(&format!("{ID}: {error:#}"));
        }
    }
    fn me(&self) -> String {
        self.model.me.snapshot()["name"].as_str().unwrap_or_default().into()
    }
    /// Takes over changed settings. What isn't wanted any more stops.
    fn sync(&self, dispatch: &mut Dispatch) {
        let revision = self.settings.revision();
        let mut state = self.state();
        if state.revision == Some(revision) {
            return;
        }
        state.revision = Some(revision);
        let data = self.settings.data_shared();
        self.cache.configure(&data["cache"]);
        state.context.configure(&data["context"]);
        drop(state);
        let (on, sending) = (data["enabled"] == true, data["sendMode"] == true);
        self.cancel(dispatch, |own, _, _| !on || own && !sending);
        self.show();
    }
    fn cancel(&self, dispatch: &mut Dispatch, gone: impl Fn(bool, &Message, &State) -> bool) {
        let mut state = self.state();
        let mut queue = std::mem::take(&mut state.queue);
        let (ids, own) = queue.cancel(|sending, message| gone(sending, message, &state));
        state.queue = queue;
        drop(state);
        if let Some(worker) = &*self.worker.lock().unwrap() {
            worker.cancel(&ids);
        }
        if own > 0 {
            self.tell(dispatch, &self.say("translationQueueCancelled", &[&own.to_string()]));
        }
    }
    fn channel_changed(&self, dispatch: &mut Dispatch, slot: u64, channel: Option<u64>) {
        {
            let mut state = self.state();
            let before = match channel {
                Some(channel) => state.channels.insert(slot, channel),
                None => state.channels.remove(&slot),
            };
            if before == channel {
                return;
            }
            *state.changes.entry(slot).or_default() += 1;
        }
        self.cancel(dispatch, |own, message, state| own && !state.is_there(message.slot));
    }

    fn incoming(&self, packet: &'static str, version: u32, event: &Event) {
        let text = text::plain(text_of(event, "message"));
        if text.is_empty() {
            return;
        }
        let mut state = self.state();
        let channel = state.channel(packet, event);
        let sender = or(text_of(event, "name"), or(text_of(event, "authorName"), "Unknown")).to_owned();
        let mut message = self.message(packet, version, event.clone(), text, channel.clone(), sender);
        self.look_back(&state, &mut message);
        state.context.add(&channel, &message.sender, &message.text, false, None);
        state.queue.add(false, &channel, message);
    }
    fn outgoing(&self, packet: &'static str, version: u32, event: &Event) {
        let written = text_of(event, "message");
        let link = written.contains("ChatLinkAction") || written.contains("chatLinkAction");
        let shown = text::shown(written);
        // A # at the end means: send it as it is, without the #.
        let marked = shown.strip_suffix('#').filter(|_| !link);
        let event = match marked {
            Some(without) => with_message(event, written.replacen(&shown, without, 1)),
            None => event.clone(),
        };
        let text = if link { String::new() } else { text::plain(text_of(&event, "message")) };
        let mut state = self.state();
        let channel = state.channel(packet, &event);
        let sender = or(&self.me(), "Me").to_owned();
        let mut message = self.message(packet, version, event, text, channel.clone(), sender);
        message.direct = link || marked.is_some() || message.text.is_empty();
        message.slot = (packet == "C_CHAT").then(|| state.slot(&message.event)).flatten();
        if message.slot.is_some_and(|slot| slot.channel.is_none()) {
            message.context = None;
        }
        state.queue.add(true, &channel, message);
    }
    fn message(&self, packet: &'static str, version: u32, event: Event, text: String, channel: String, sender: String) -> Message {
        let data = self.settings.data_shared();
        let sending = packet.starts_with('C');
        let language = |key: &str| data[key].as_str().unwrap_or(AUTO).to_owned();
        let first = Service::of(&data, if sending { Way::Send } else { Way::Receive });
        let second = Some(Service::of(&data, Way::Fallback)).filter(|second| !second.pick.is_same(&first.pick));
        let task = Task {
            text: text.clone(),
            source: if sending { AUTO.into() } else { language("sourceLang") },
            target: language(if sending { "sendLang" } else { "targetLang" }),
            sending,
            cached: data["useCache"] != false,
            first,
            second,
            before: Before::default(),
        };
        Message { packet, version, event, text, sending, direct: false, context: Some(channel), slot: None, sender, seen: 0, task }
    }
    /// Gives a message what was said before it.
    fn look_back(&self, state: &State, message: &mut Message) {
        let entries = state.context.of(message.context.as_deref(), message.sending);
        message.seen = entries.len();
        message.task.before = Before {
            entries,
            wanted: state.context.limit(message.sending) != 0,
            sender: message.sender.clone(),
            me: self.me(),
        };
    }

    /// Starts what can start, and shows and sends what is done.
    fn poll(&self, dispatch: &mut Dispatch) {
        self.sync(dispatch);
        let mut any = false;
        loop {
            let done = self.worker.lock().unwrap().as_ref().map(Worker::take).unwrap_or_default();
            let mut state = self.state();
            for (id, outcome) in done {
                state.queue.done(id, outcome);
            }
            let next = state.queue.next();
            match next {
                None => break,
                Some(Next::Start(id)) => self.start(&mut state, id),
                Some(Next::Finish(message, outcome)) => {
                    drop(state);
                    any = true;
                    self.finish(dispatch, message, outcome);
                }
            }
        }
        if any {
            self.show();
        }
    }
    fn start(&self, state: &mut State, id: u64) {
        let mut queue = std::mem::take(&mut state.queue);
        if let Some(message) = queue.get(id) {
            if message.direct {
                let result = Ok(Translated { text: message.text.clone(), from: From::Skipped });
                queue.done(id, Outcome { result, first_failure: None });
            } else {
                if message.sending {
                    self.look_back(state, message);
                }
                let log = if state.log {
                    let chat = self.chat.clone();
                    Log::new(move |text| chat.log(&text))
                } else {
                    Log::default()
                };
                let task = message.task.clone();
                match &*self.worker.lock().unwrap() {
                    Some(worker) => worker.start(id, task, log),
                    None => {
                        queue.cancel(|_, _| true);
                    }
                }
            }
        }
        state.queue = queue;
    }
    /// How a message went, for the settings page.
    fn remember(&self, message: &Message, outcome: &Outcome) {
        if message.direct {
            return;
        }
        let reason = |failure: &Failure| self.reason(failure);
        let first = message.task.first.pick.title();
        let second = message.task.second.as_ref().map(|service| service.pick.title());
        let helper = second.filter(|_| outcome.first_failure.is_some());
        let mut last = json!({"model":helper.unwrap_or(first)});
        if let Some(failure) = &outcome.first_failure {
            last["first"] = json!({"model":first,"error":reason(failure)});
        }
        match &outcome.result {
            Ok(done) if done.from != From::Service && outcome.first_failure.is_none() => last = Value::Null,
            Ok(_) => {}
            Err(failure) => last["error"] = reason(failure).into(),
        }
        self.state().last[usize::from(message.sending)] = last;
    }
    fn reason(&self, failure: &Failure) -> String {
        failure.reason(self.settings.data_shared()["interfaceLanguage"].as_str().unwrap_or_default())
    }
    fn failed(&self, dispatch: &mut Dispatch, message: &Message, first: Option<&Failure>, failure: &Failure) {
        let way = if message.sending { "Outgoing" } else { "Incoming" };
        self.chat.log(&format!("{way} message translation failed: {}", failure.message));
        let mut reason = self.reason(failure);
        if let Some(first) = first.filter(|_| !matches!(failure.kind, Kind::TaskTimeout(_) | Kind::NotDelivered)) {
            reason = format!("{} / {reason}", self.reason(first));
        }
        let text = if message.sending {
            self.say("translationSendFailed", &[&message.text, &reason])
        } else {
            format!("({reason})")
        };
        self.tell(dispatch, &text);
    }
    /// What stands before a translation: who did it, and with how many earlier messages.
    fn label(&self, message: &Message, done: &Translated, first_failure: Option<&Failure>) -> String {
        let service = message.task.second.as_ref().filter(|_| first_failure.is_some()).unwrap_or(&message.task.first);
        let mut label = match done.from {
            From::Cache => "Cache".into(),
            _ => text::short_model(service.pick.title()),
        };
        if message.seen > 0 && done.from != From::Cache && label != "Google" {
            label += &format!(" +{}", message.seen);
        }
        if let Some(failure) = first_failure {
            label += &format!(", {}", self.reason(failure));
        }
        label
    }
    fn finish(&self, dispatch: &mut Dispatch, message: Message, outcome: Outcome) {
        self.remember(&message, &outcome);
        let first = outcome.first_failure.as_ref();
        let done = match &outcome.result {
            Ok(done) => done,
            Err(failure) => return self.failed(dispatch, &message, first, failure),
        };
        let same = done.from == From::Skipped || done.text == message.text;
        if same && !message.sending {
            return;
        }
        let label = self.label(&message, done, first);
        let event = match (message.sending, same) {
            (true, true) => message.event.clone(),
            (true, false) => with_message(&message.event, format!("<FONT>{}</FONT>", done.text)),
            (false, _) => {
                let text = if self.plain { text::plain_letters(&done.text) } else { done.text.clone() };
                with_message(&message.event, format!("<FONT>({label}) {text}</FONT>"))
            }
        };
        if !matches!(dispatch.write_message(message.sending, message.packet, Some(message.version), &event), Ok(true)) {
            let failure = Failure::of(Kind::NotDelivered, "Chat message could not be delivered");
            return self.failed(dispatch, &message, None, &failure);
        }
        if !message.sending {
            return;
        }
        if let Some(channel) = message.context.as_deref().filter(|_| !message.text.is_empty()) {
            let (text, original) = if same { (&message.text, None) } else { (&done.text, Some(message.text.as_str())) };
            self.state().context.add(channel, &message.sender, text, true, original);
        }
        if !same {
            self.tell(dispatch, &format!("({label}) {}", message.text));
        }
    }

    /// Shows the settings page what happens in the game.
    fn show(&self) {
        let state = self.state();
        let watched = state.watched.as_ref();
        self.desk.show(json!({
            "log": state.log,
            "cache": self.cache.stats(),
            "receive": state.last[0],
            "send": state.last[1],
            "context": watched.map(|(channel, page)| state.context.page(channel.as_deref(), *page, 20)),
            "kept": state.context.total(),
            "answer": state.answer,
        }));
    }
    fn take_orders(&self) {
        for order in self.desk.orders() {
            if let Some(on) = order["log"].as_bool() {
                self.state().log = on;
            }
            let channel = order["channel"].as_str();
            if let Some(page) = order["page"].as_u64() {
                self.state().watched = (page > 0).then(|| (channel.map(str::to_owned), page as usize));
            }
            if order["forget"] == true {
                self.state().context.clear(channel);
            }
            if let Some(mut answer) = self.cache.order(&order) {
                answer["n"] = order["n"].clone();
                self.state().answer = answer;
            }
        }
        self.show();
    }
    fn welcome(&self, dispatch: &mut Dispatch) {
        let data = self.settings.data_shared();
        if data["sendMode"] != true {
            return;
        }
        let stats = self.cache.stats();
        let count = |key: &str| stats[key].as_u64().unwrap_or_default();
        let (hits, all) = (count("hits").to_string(), (count("hits") + count("misses")).to_string());
        let language = data["sendLang"].as_str().unwrap_or_default();
        self.tell(dispatch, &self.say("welcomeStatusMessage", &[language, &hits, &all]));
        let names = Way::ALL.map(|way| Service::of(&data, way).pick.title().to_owned());
        self.tell(dispatch, &self.say("welcomeModelMessage", &[&names[0], &names[1], &names[2]]));
    }
    fn close(&self) {
        // The worker stops and saves once nobody can give it orders.
        self.worker.lock().unwrap().take();
        let mut state = self.state();
        state.queue = Queue::default();
        state.context.clear(None);
    }
}
impl State {
    fn slot(&self, event: &Event) -> Option<Slot> {
        let number = number(event, "channel")?.checked_sub(PRIVATE).filter(|number| *number < TOOLBOX)?;
        Some(Slot {
            number,
            channel: self.channels.get(&number).copied(),
            changes: self.changes.get(&number).copied().unwrap_or_default(),
        })
    }
    fn is_there(&self, slot: Option<Slot>) -> bool {
        slot.is_none_or(|slot| {
            self.channels.get(&slot.number).copied() == slot.channel
                && self.changes.get(&slot.number).copied().unwrap_or_default() == slot.changes
        })
    }
    /// The name of a message's channel, the same for both ways.
    fn channel(&self, packet: &str, event: &Event) -> String {
        let number = number(event, "channel").unwrap_or_default();
        match packet {
            "S_WHISPER" => format!("whisper_{}", or(text_of(event, "name"), "unknown")),
            "C_WHISPER" => format!("whisper_{}", or(text_of(event, "target"), "unknown")),
            "S_PRIVATE_CHAT" => format!("private_{number}"),
            _ => match Some(packet).filter(|packet| *packet == "C_CHAT").and_then(|_| self.slot(event)?.channel) {
                Some(channel) => format!("private_{channel}"),
                None => format!("chat_{number}"),
            },
        }
    }
}

pub fn install(
    root: &Path,
    runtime: &mut Runtime,
    owner: &Owner,
    dispatch: &mut Dispatch,
    chat: Arc<Chat>,
    _clock: Millis,
    services: &Services,
) -> Result<Port> {
    install_with(root, runtime, owner, dispatch, chat, services, Arc::new(Internet::new()?))
}
fn install_with(
    root: &Path,
    runtime: &mut Runtime,
    owner: &Owner,
    dispatch: &mut Dispatch,
    chat: Arc<Chat>,
    services: &Services,
    web: Arc<dyn Web>,
) -> Result<Port> {
    let model = services.model.clone().context("Translate Chat AI requires native game state")?;
    let settings = services.settings.get(ID)?;
    let cache = Cache::shared(&cache::file(&root.join("modules")));
    let game = services.client.as_ref().map_or(0, |client| client.game_pid);
    let desk = services.settings.open_desk(ID, game.into());
    let translator = Arc::new(Translator {
        state: Mutex::default(),
        settings: settings.clone(),
        worker: Mutex::new(Some(Worker::new(web, cache.clone(), services.wake.clone())?)),
        cache,
        model,
        chat,
        prefix: services.label(ID, ID),
        plain: services.publisher == "eme",
        desk: desk.clone(),
    });
    translator.sync(dispatch);
    // The desk keeps this closure, so it must not keep the desk.
    let page = Arc::downgrade(&translator);
    desk.on_order(Arc::new(move || {
        if let Some(translator) = page.upgrade() {
            translator.take_orders();
        }
    }));

    for name in ["S_JOIN_PRIVATE_CHANNEL", "S_LEAVE_PRIVATE_CHANNEL"] {
        let state = translator.clone();
        runtime.hook_parsed_readonly(owner, dispatch, name, 2, HookOptions::default(), move |dispatch, event, _, _| {
            let channel = number(event, "channelId")?;
            if name == "S_JOIN_PRIVATE_CHANNEL" {
                let slot = number(event, "index").filter(|slot| *slot < TOOLBOX)?;
                state.channel_changed(dispatch, slot, Some(channel));
            } else {
                let slots: Vec<u64> =
                    state.state().channels.iter().filter(|(_, there)| **there == channel).map(|(slot, _)| *slot).collect();
                slots.into_iter().for_each(|slot| state.channel_changed(dispatch, slot, None));
            }
            None
        })?;
    }
    let newer = if dispatch.major_patch_version() >= 108 { 4 } else { 3 };
    for (name, version) in [("S_CHAT", newer), ("S_WHISPER", newer), ("S_PRIVATE_CHAT", 1), ("C_WHISPER", 1), ("C_CHAT", 1)] {
        let state = translator.clone();
        let sending = name.starts_with('C');
        let options = HookOptions { order: if sending { 0. } else { 100. }, ..HookOptions::default() };
        runtime.hook_parsed_readonly(owner, dispatch, name, version, options, move |dispatch, event, _, _| {
            if !state.settings.enabled("enabled") || sending && !state.settings.enabled("sendMode") {
                return None;
            }
            state.sync(dispatch);
            if sending {
                if name == "C_CHAT" && number(event, "channel") == Some(PRIVATE + TOOLBOX) {
                    return None;
                }
                state.outgoing(name, version, event);
                state.poll(dispatch);
                return Some(false);
            }
            let own = if name == "S_PRIVATE_CHAT" {
                let me = state.me();
                !me.is_empty() && text_of(event, "authorName") == me
            } else {
                number(event, "gameId").is_some_and(|id| state.model.me.is(id))
            };
            if !own {
                state.incoming(name, version, event);
                state.poll(dispatch);
            }
            None
        })?;
    }
    let state = translator.clone();
    runtime.on(owner, "game.leave_loading_screen", false, move |_, dispatch, _| {
        state.welcome(dispatch);
        Ok(())
    })?;
    let state = translator.clone();
    runtime.on(owner, "game.leave_game", false, move |_, _, _| {
        let (ids, _) = {
            let mut state = state.state();
            state.channels.clear();
            state.changes.clear();
            state.context.clear(None);
            state.queue.cancel(|_, _| true)
        };
        if let Some(worker) = &*state.worker.lock().unwrap() {
            worker.cancel(&ids);
        }
        state.show();
        Ok(())
    })?;
    let bank = services.settings.clone();
    runtime.register_command(owner, &["tai", "translateai"], move |_, _, _| {
        bank.request_window(ID);
        Ok(Value::Null)
    })?;
    let (cleanup, poll) = (translator.clone(), translator);
    Ok(Port {
        settings: Some(settings),
        save: true,
        cleanup: Some(Arc::new(move || cleanup.close())),
        poll: Some(Arc::new(move |dispatch| {
            poll.poll(dispatch);
            Ok(())
        })),
        ..Port::new(owner)
    })
}

#[cfg(test)]
mod tests;
