//! What TCC does in a connection: the game's packets go to TCC's rules (`toolbox-tcc`), and
//! what the rules decide goes to the game, the web or TCC's windows.
//!
//! The network thread only copies packets into a queue. A worker takes them apart, runs the rules and
//! wakes the windows, so TCC can never hold the game up.
use crate::{data, ID};
use anyhow::Result;
use serde_json::{json, Value};
use std::{
    path::{Path, PathBuf},
    sync::{atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering}, mpsc, Arc, Mutex, OnceLock},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use toolbox_core::{compile_def_str, CompiledDefinition};
use toolbox_plugin::{
    chat::Chat, game_model, packet, ports::{Millis, Port, Services}, query::{Broker, Request, Ticket, WakeRegistration},
    runtime::{Owner, Runtime}, transport::WakeSlot, CowHookOutcome, Dispatch, FieldValue, HookFilter, HookOptions, RawHookOutcome,
};
use toolbox_tcc::{chat, game, Action, Event, GameAction, HttpRequest, NotificationType, Packet, Shared, Tcc, UiAction, WindowId};

/// What may wait at most.
const QUEUE: usize = 16_384;

pub(crate) enum Work {
    Packet { name: &'static str, layout: Arc<CompiledDefinition>, bytes: Box<[u8]>, time: i64 },
    Event(Event),
    /// `tcc notify` and other calls on the state.
    Call(Box<dyn FnOnce(&mut Tcc) + Send>),
}
/// What the network thread has to know about the settings, without waiting for the worker.
#[derive(Default)]
struct Switches { lfg: AtomicBool, player_menu: AtomicBool, chat: AtomicBool, in_game_chat: AtomicBool }

static HOST: Mutex<Option<Arc<Host>>> = Mutex::new(None);
/// The one that runs.
pub fn host() -> Arc<Host> { HOST.lock().unwrap().get_or_insert_with(Default::default).clone() }
/// Saves what changed and ends the worker. The next one starts anew.
pub fn end() {
    let Some(host) = HOST.lock().unwrap().take() else { return };
    let (done, wait) = mpsc::channel::<()>();
    host.call(move |t| { t.finish(); drop(done); });
    let _ = wait.recv_timeout(Duration::from_secs(1));
    // The windows' tasks can keep it alive.
    host.ended.store(true, Ordering::Release);
    *host.windows.lock().unwrap() = None;
}

/// TCC's one home. It outlives connections, so windows and history stay between logins.
#[derive(Default)]
pub struct Host {
    running: OnceLock<Running>,
    /// Called when a window has something new to show.
    windows: Mutex<Option<Arc<dyn Fn() + Send + Sync>>>,
    /// Counts connections; only the newest one is listened to.
    session: AtomicU64,
    game: AtomicU32,
    outgoing: Mutex<Vec<GameAction>>,
    network: Mutex<Option<WakeSlot>>,
    /// The connection's way to read the game's own data, and what was asked.
    queries: Mutex<Option<Queries>>,
    web: OnceLock<tokio::sync::mpsc::UnboundedSender<(u64, HttpRequest)>>,
    log: Mutex<Option<Arc<Chat>>>,
    /// The language whose tables were asked for last.
    language: Mutex<String>,
    /// Whether tables and icons may be brought up to date. Only the app itself turns it on.
    pub(crate) online: AtomicBool,
    pub(crate) icons_checked: AtomicBool,
    greeted: AtomicBool,
    /// `tcc debug`: what the windows send to the game is written to the log.
    debug: AtomicBool,
    /// TCC was never used in this folder before.
    first_start: AtomicBool,
    switches: Switches,
    ended: AtomicBool,
}
struct Queries { broker: Arc<Broker>, client: u64, owner: Owner, asked: Vec<(u64, String, Ticket)>, _wake: WakeRegistration }
struct Running { tcc: Shared, work: mpsc::Sender<Work>, /** How much waits in the queue. */ waiting: Arc<AtomicUsize> }

pub fn clock() -> i64 { SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |time| time.as_millis() as i64) }

impl Host {
    /// The state behind every window, started on first use.
    pub fn start(self: &Arc<Self>, folder: &Path) -> Shared {
        self.running.get_or_init(|| {
            self.first_start.store(!folder.join(toolbox_tcc::settings::FILE).exists(), Ordering::Release);
            let tcc = Shared::new(Tcc::open(folder, clock()));
            self.settings_changed(&tcc.lock());
            self.load_tables(&tcc.lock(), &tcc);
            let (work, queue) = mpsc::channel();
            let waiting = Arc::<AtomicUsize>::default();
            let (host, state, left) = (Arc::downgrade(self), tcc.clone(), waiting.clone());
            let _ = std::thread::Builder::new().name("tcc".into()).spawn(move || worker(&host, &state, &queue, &left));
            Running { tcc, work, waiting }
        }).tcc.clone()
    }
    /// Allow downloads from now on: call before [`Host::start`].
    pub fn go_online(&self) { self.online.store(true, Ordering::Release); }
    /// Load the tables of the wanted language, unless they are there or on their way.
    fn load_tables(self: &Arc<Self>, t: &Tcc, tcc: &Shared) {
        let language = toolbox_tcc::game::language(t);
        let mut asked = self.language.lock().unwrap();
        if *asked == language { return; }
        *asked = language.to_owned();
        data::load(Arc::downgrade(self), tcc.clone(), t.folder.clone(), asked.clone());
    }
    pub fn state(&self) -> Option<Shared> { self.running.get().map(|running| running.tcc.clone()) }
    pub fn on_change(&self, wake: Arc<dyn Fn() + Send + Sync>) { *self.windows.lock().unwrap() = Some(wake); }
    /// The game TCC belongs to, 0 for none.
    pub fn game(&self) -> u32 { self.game.load(Ordering::Acquire) }
    pub(crate) fn push(&self, work: Work) {
        // A full queue means the worker is far behind; dropping beats stopping the game.
        let Some(running) = self.running.get() else { return };
        if running.waiting.fetch_add(1, Ordering::AcqRel) < QUEUE { let _ = running.work.send(work); } else { running.waiting.fetch_sub(1, Ordering::AcqRel); }
    }
    pub fn event(&self, event: Event) { self.push(Work::Event(event)); }
    fn call(&self, change: impl FnOnce(&mut Tcc) + Send + 'static) { self.push(Work::Call(Box::new(change))); }
    /// Carry out what the rules left to do, except for what the windows do themselves.
    pub fn carry_out(self: &Arc<Self>, action: Action) {
        match action {
            Action::Game(action) => {
                // Without a game there is nobody to tell.
                if self.game() == 0 { return; }
                self.outgoing.lock().unwrap().push(action);
                let wake = self.network.lock().unwrap().as_ref().and_then(|slot| slot.lock().unwrap().clone());
                if let Some(wake) = wake { wake(); }
            }
            Action::Ui(_) => {}
            Action::Log(line) => match &*self.log.lock().unwrap() { Some(chat) => chat.log(&format!("[TCC] {line}")), None => eprintln!("[TCC] {line}") },
            Action::Query { id, path, arguments, attribute } => self.ask(id, path, &arguments, attribute),
            Action::Http { id, request } => {
                if self.web.get_or_init(|| web(Arc::downgrade(self))).send((id, request)).is_err() {
                    self.event(Event::Http { id, result: Err("TCC's web connection could not start".into()) });
                }
            }
        }
    }
    fn ask(&self, id: u64, path: String, arguments: &[String], attribute: String) {
        // The game compares numbers with numbers.
        let arguments: Vec<Value> = arguments.iter().map(|text| text.parse::<i64>().map_or_else(|_| json!(text), |number| json!(number))).collect();
        let request = Request { query: path, arguments: Value::Array(arguments), find_all: false, children: false, attribute_filter: json!([attribute]) };
        if let Some(queries) = &mut *self.queries.lock().unwrap() {
            if let Ok(ticket) = queries.broker.request(queries.client, &queries.owner, request, 30_000) {
                queries.asked.push((id, attribute, ticket));
                return;
            }
        }
        self.event(Event::Query { id, value: String::new() });
    }
    fn answers(&self) {
        let mut queries = self.queries.lock().unwrap();
        let Some(queries) = &mut *queries else { return };
        queries.asked.retain(|(id, attribute, ticket)| {
            let Some(answer) = ticket.poll() else { return true };
            let value = answer.ok().map(|row| match &row["attributes"][attribute.as_str()] {
                Value::String(text) => text.clone(), Value::Null => String::new(), other => other.to_string(),
            }).unwrap_or_default();
            self.event(Event::Query { id: *id, value });
            false
        });
    }
    fn settings_changed(&self, t: &Tcc) {
        let (s, now) = (&t.settings, Ordering::Relaxed);
        self.switches.lfg.store(s.lfg_window_settings.enabled, now);
        self.switches.player_menu.store(s.enable_player_menu, now);
        self.switches.chat.store(s.chat_enabled(), now);
        self.switches.in_game_chat.store(s.show_ingame_chat, now);
    }
}
/// TCC's web requests (webhooks, Moongourd, the notice): one thread, many at once.
fn web(host: std::sync::Weak<Host>) -> tokio::sync::mpsc::UnboundedSender<(u64, HttpRequest)> {
    let (send, mut requests) = tokio::sync::mpsc::unbounded_channel::<(u64, HttpRequest)>();
    let _ = std::thread::Builder::new().name("tcc-web".into()).spawn(move || {
        let Ok(runtime) = tokio::runtime::Builder::new_current_thread().enable_all().build() else { return };
        runtime.block_on(async move {
            let Ok(client) = reqwest::Client::builder().no_hickory_dns().timeout(Duration::from_secs(20)).build() else { return };
            let mut running = tokio::task::JoinSet::new();
            loop {
                tokio::select! {
                    request = requests.recv() => {
                        let Some((id, request)) = request else { return };
                        let (client, host) = (client.clone(), host.clone());
                        running.spawn(async move {
                            let result = fetch(&client, request).await.map_err(|error| format!("{error:#}"));
                            if let Some(host) = host.upgrade() { host.event(Event::Http { id, result }); }
                        });
                    }
                    Some(_) = running.join_next(), if !running.is_empty() => {}
                }
            }
        });
    });
    send
}
async fn fetch(client: &reqwest::Client, request: HttpRequest) -> Result<String> {
    const LIMIT: usize = 16 << 20;
    let url = reqwest::Url::parse(request.url.trim())?;
    anyhow::ensure!(matches!(url.scheme(), "http" | "https"), "The address must start with http:// or https://");
    let mut call = client.request(request.method.parse()?, url);
    for (name, value) in request.headers { call = call.header(name, value); }
    if let Some(body) = request.body { call = call.body(body); }
    let mut answer = call.send().await?.error_for_status()?;
    let mut bytes = vec![];
    while let Some(chunk) = answer.chunk().await? {
        anyhow::ensure!(bytes.len() + chunk.len() <= LIMIT, "The answer is too large");
        bytes.extend_from_slice(&chunk);
    }
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}
fn worker(host: &std::sync::Weak<Host>, tcc: &Shared, queue: &mpsc::Receiver<Work>, waiting: &AtomicUsize) {
    let (mut last_tick, mut last_game) = (0, 0);
    loop {
        let first = match queue.recv_timeout(Duration::from_millis(100)) {
            Ok(work) => Some(work), Err(mpsc::RecvTimeoutError::Timeout) => None, Err(_) => return,
        };
        let Some(host) = host.upgrade().filter(|host| !host.ended.load(Ordering::Acquire)) else { return };
        // Taken apart before locking: the windows draw from the same state.
        let ready: Vec<_> = first.into_iter().chain(queue.try_iter().take(255)).inspect(|_| { waiting.fetch_sub(1, Ordering::AcqRel); }).filter_map(read).collect();
        let (actions, changed) = {
            let mut t = tcc.lock();
            for work in ready {
                match work {
                    Ready::Packet(packet) => t.packet(&packet), Ready::Event(event) => t.event(event), Ready::Call(call) => call(&mut t),
                }
            }
            let now = clock();
            if now - last_tick >= 100 { last_tick = now; t.tick(now); }
            host.settings_changed(&t);
            host.load_tables(&t, tcc);
            let (own, outside) = t.take_actions().into_iter().partition::<Vec<_>, _>(|action| matches!(action, Action::Ui(_)));
            for action in own { t.act(action); }
            let moved = std::mem::replace(&mut last_game, host.game()) != host.game();
            (outside, t.is_dirty() || t.has_actions() || moved)
        };
        for action in actions { host.carry_out(action); }
        if changed { if let Some(wake) = host.windows.lock().unwrap().clone() { wake(); } }
    }
}
enum Ready { Packet(Packet), Event(Event), Call(Box<dyn FnOnce(&mut Tcc) + Send>) }
fn read(work: Work) -> Option<Ready> {
    Some(match work {
        Work::Packet { name, layout, bytes, time } => Ready::Packet(Packet { name, time, fields: layout.parse(&bytes).ok()? }),
        Work::Event(event) => Ready::Event(event), Work::Call(call) => Ready::Call(call),
    })
}

fn integer(value: &Value) -> u32 { value.as_u64().or_else(|| value.as_str()?.parse().ok()).unwrap_or(0) as u32 }
fn text<'a>(fields: &'a game_model::Packet, name: &str) -> &'a str {
    match fields.get(name) { Some(FieldValue::String(text)) => text, _ => "" }
}
fn number(fields: &game_model::Packet, name: &str) -> u32 {
    match fields.get(name) { Some(FieldValue::Bool(on)) => u32::from(*on), Some(value) => value.as_u64().unwrap_or(0) as u32, None => 0 }
}
/// A line TCC's changed chat window of the game listens to.
fn link(dispatch: &mut Dispatch, message: &str) -> Result<()> {
    packet::send(dispatch, "S_CHAT", 3, json!({"channel": 18, "name": "tccChatLink", "message": message})).map(drop)
}
fn tell_in_game_chat(host: &Host, dispatch: &mut Dispatch) -> Result<()> {
    if !host.switches.chat.load(Ordering::Relaxed) { return Ok(()); }
    link(dispatch, if host.switches.in_game_chat.load(Ordering::Relaxed) { ":tcc-chatOn:" } else { ":tcc-chatOff:" })
}

/// How a message is laid out, so that the worker can take it apart.
fn layout(dispatch: &mut Dispatch, name: &str) -> Result<Arc<CompiledDefinition>> {
    let version = dispatch.latest_version(name)?;
    let source = dispatch.definition_source(name, version)?;
    Ok(Arc::new(compile_def_str(&source, dispatch.has_packet_padding(name))?))
}
/// The number and the name of the system message in a packet, for the rules. Only the network thread can ask for the name.
fn message_name(dispatch: &Dispatch, message: &str) -> Option<(u16, String)> {
    let number = chat::system::number(message)?;
    Some((number, dispatch.parse_system_message(&format!("@{number}")).ok()?.id))
}

pub(crate) fn install(root: &Path, runtime: &mut Runtime, owner: &Owner, dispatch: &mut Dispatch, chat: Arc<Chat>, _: Millis, services: &Services) -> Result<Port> {
    let host = host();
    host.start(&folder(root));
    let session = host.session.fetch_add(1, Ordering::AcqRel) + 1;
    host.game.store(services.client.as_ref().map_or(0, |client| client.game_pid), Ordering::Release);
    *host.network.lock().unwrap() = Some(services.wake.clone());
    host.outgoing.lock().unwrap().clear();
    *host.log.lock().unwrap() = Some(chat.clone());
    *host.queries.lock().unwrap() = match &services.client {
        Some(client) => Some(Queries { broker: client.queries.clone(), client: client.client_id, owner: owner.clone(), asked: vec![],
            _wake: client.queries.bind_waker(owner, services.wake.clone())? }),
        None => None,
    };
    for (name, layout) in toolbox_tcc::layouts() {
        if dispatch.opcode_for_name(name).is_some() && dispatch.latest_version(name).is_err() {
            dispatch.add_definition(name, 1, layout, false)?;
        }
    }
    // ---- everything the rules read
    let mut missing = vec![];
    for name in toolbox_tcc::packets() {
        if dispatch.opcode_for_name(name).is_none() { missing.push(name); continue; }
        let Ok(layout) = layout(dispatch, name) else { missing.push(name); continue };
        let host = host.clone();
        let message = match name { "S_SYSTEM_MESSAGE" => Some("message"), "S_SYSTEM_MESSAGE_LOOT_ITEM" => Some("sysmsg"), _ => None };
        let options = HookOptions { order: -1_000_000., filter: HookFilter { fake: Some(false), incoming: None, modified: None, silenced: None }, once: false };
        runtime.hook_raw(owner, dispatch, name, options, move |dispatch, _, bytes, _, _, _| {
            if host.session.load(Ordering::Relaxed) == session {
                let named = message.and_then(|field| message_name(dispatch, text(&layout.parse(bytes).ok()?, field)));
                if let Some((number, name)) = named { host.call(move |t| { Arc::make_mut(&mut t.game.message_names).insert(number, name); }); }
                host.push(Work::Packet { name, layout: layout.clone(), bytes: bytes.into(), time: clock() });
            }
            RawHookOutcome::Pass
        })?;
    }
    if !missing.is_empty() { chat.log(&format!("[TCC] The toolbox can't read {}; what depends on them stays empty.", missing.join(", "))); }
    // ---- the game's own windows that TCC replaces
    type Switch = fn(&Switches) -> &AtomicBool;
    let replaced: [(&str, Switch); 4] = [("S_ANSWER_INTERACTIVE", |s| &s.player_menu), ("S_SHOW_PARTY_MATCH_INFO", |s| &s.lfg),
        ("S_PARTY_MEMBER_INFO", |s| &s.lfg), ("S_SHOW_CANDIDATE_LIST", |s| &s.lfg)];
    for (name, switch) in replaced {
        if dispatch.opcode_for_name(name).is_none() { continue; }
        let host = host.clone();
        runtime.hook_raw(owner, dispatch, name, HookOptions::default(), move |_, _, _, _, _, _| {
            if switch(&host.switches).load(Ordering::Relaxed) { RawHookOutcome::Silenced } else { RawHookOutcome::Pass }
        })?;
    }
    // ---- chat lines other mods make
    let made = |order| HookOptions { order, filter: HookFilter { fake: Some(true), ..HookFilter::default() }, once: false };
    let translated = |host: &Host, fields: &_, channel| {
        let message = text(fields, "message");
        let found = message.contains("(Translated)");
        if found { host.event(Event::TranslatedMessage { author: text(fields, "name").into(), channel, message: message.into(), gm: number(fields, "gm") != 0 }); }
        found
    };
    let to = host.clone();
    runtime.hook_parsed_cow(owner, dispatch, "S_CHAT", 3, made(999.), move |_, fields, _, _| {
        if !to.switches.chat.load(Ordering::Relaxed) { return CowHookOutcome::Pass; }
        if translated(&to, fields, number(fields, "channel")) || text(fields, "name") != "tccChatLink" { CowHookOutcome::Silenced } else { CowHookOutcome::Pass }
    })?;
    let to = host.clone();
    runtime.hook_parsed_readonly(owner, dispatch, "S_WHISPER", 3, made(999.), move |_, fields, _, _| {
        // 301 is TCC's own number for a received whisper.
        if to.switches.chat.load(Ordering::Relaxed) { translated(&to, fields, 301); }
        None
    })?;
    let to = host.clone();
    runtime.hook_parsed_readonly(owner, dispatch, "S_PRIVATE_CHAT", 1, made(999.), move |_, fields, _, _| {
        let message = text(fields, "message");
        let on = message.contains(":true");
        if message.contains(":tcc-chatMode:") { to.call(move |t| game::set_chat_open(t, on)); }
        else if message.contains(":tcc-uiMode:") { to.call(move |t| game::set_ui_on(t, on)); }
        else {
            // `[Mod] text`
            let (author, message) = match message.split_once(']') { Some((author, rest)) => (author.get(1..).unwrap_or(""), rest.get(1..).unwrap_or("")), None => ("", message) };
            to.event(Event::ChatMessage { author: author.into(), channel: number(fields, "channel"), message: message.into() });
        }
        None
    })?;
    if let Ok(layout) = layout(dispatch, "S_JOIN_PRIVATE_CHANNEL") {
        let to = host.clone();
        runtime.hook_raw(owner, dispatch, "S_JOIN_PRIVATE_CHANNEL", made(999.), move |_, _, bytes, _, _, _| {
            to.push(Work::Packet { name: "S_JOIN_PRIVATE_CHANNEL", layout: layout.clone(), bytes: bytes.into(), time: clock() });
            RawHookOutcome::Pass
        })?;
    }
    // ---- what the changed chat window of the game must know
    let (to, timers, me) = (host.clone(), runtime.clone(), owner.clone());
    runtime.hook_raw(owner, dispatch, "C_LOAD_TOPO_FIN", HookOptions::default(), move |_, _, _, _, _, _| {
        if to.switches.chat.load(Ordering::Relaxed) {
            let to = to.clone();
            let _ = timers.clone().timer(&me, 2000, None, move |_, dispatch, _| { link(dispatch, ":tcc-proxyOn:")?; tell_in_game_chat(&to, dispatch) });
        }
        RawHookOutcome::Pass
    })?;
    let to = host.clone();
    runtime.hook_raw(owner, dispatch, "S_LOGIN", HookOptions::default(), move |dispatch, _, _, _, _, _| {
        let _ = tell_in_game_chat(&to, dispatch);
        RawHookOutcome::Pass
    })?;
    // ---- commands
    let (to, lines) = (host.clone(), chat.clone());
    runtime.register_command(owner, &["tcc"], move |_, dispatch, args| {
        if args.first().map(String::as_str) == Some("notify") {
            let part = |i: usize| args.get(i).cloned().unwrap_or_default();
            let (title, message, kind, seconds) = (part(1), part(2), part(3), part(4));
            lines.message(dispatch, Some("TCC"), &format!("<font color=\"#cccccc\">Sending notification: </font><font color=\"#42F5AD\">{title} {message} {kind} {seconds}</font>"))?;
            to.push(Work::Call(Box::new(move |t| {
                let kind = NotificationType::from_name(&kind).or_else(|| NotificationType::from_i32(kind.parse().ok()?)).unwrap_or(NotificationType::Info);
                let ms = seconds.parse::<i32>().map_or(-1, |s| s.saturating_mul(1000));
                toolbox_tcc::notifications::add(t, &title, &message, kind, ms, toolbox_tcc::NotificationTemplate::Default, -1);
            })));
        }
        if args.first().map(String::as_str) == Some("debug") {
            let on = !to.debug.fetch_xor(true, Ordering::Relaxed);
            let (color, word) = if on { ("42F5AD", "en") } else { ("F05164", "dis") };
            lines.message(dispatch, Some("TCC"), &format!("<font color=\"#cccccc\">Debug mode </font><font color=\"#{color}\">{word}abled</font>"))?;
        }
        Ok(Value::Null)
    })?;
    for (name, change) in [(":tcc-chatmode", game::set_chat_open as fn(&mut Tcc, bool)), (":tcc-uimode", game::set_ui_on)] {
        let to = host.clone();
        runtime.register_command(owner, &[name], move |_, _, args| {
            let on = args.first().is_some_and(|on| on == "true");
            to.call(move |t| change(t, on));
            Ok(Value::Null)
        })?;
    }
    // The game's chat window calls these; they need no answer.
    runtime.register_command(owner, &[":tcc-proxyon:", ":tcc-chaton:", ":tcc-chatoff:"], |_, _, _| Ok(Value::Null))?;
    let (id, name) = services.client.as_ref().map_or((0, String::new()), |client| (integer(&client.server_id), client.server_name.clone()));
    let language = services.client.as_ref().map_or(String::new(), |client| client.language.clone());
    // TCC used to start with the game: its first game of the day gets the start picture.
    let (greet, first) = (!host.greeted.swap(true, Ordering::AcqRel), host.first_start.swap(false, Ordering::AcqRel));
    host.call(move |t| {
        // Private servers are not in TCC's list; the toolbox knows their name.
        (t.game.message_names, t.game.client_language) = (Default::default(), language);
        let known = t.db.server(id).filter(|server| name.is_empty() || server.name.eq_ignore_ascii_case(&name)).cloned();
        let server = known.unwrap_or_else(|| game::Server { id, name: if name.is_empty() { format!("Unknown [{id}]") } else { name }, region: "EU".into() });
        game::connect(t, server);
        if greet { t.act(Action::Ui(UiAction::Show(WindowId::Splash))); }
        if first { t.act(Action::Ui(UiAction::Show(WindowId::Welcome))); }
    });

    // A hello from or to TCC's author lights the player up for ten seconds.
    if let Some(model) = services.model.clone() {
        let (timers, me) = (runtime.clone(), owner.clone());
        runtime.hook_parsed_readonly(owner, dispatch, "S_SYSTEM_MESSAGE", 1, HookOptions::default(), move |dispatch, fields, _, _| {
            let message = text(fields, "message");
            if !message.contains("Foglio") || model.me.in_dungeon() || model.me.in_battleground() { return None; }
            if !dispatch.parse_system_message(message).is_ok_and(|m| matches!(m.id.as_str(), "SMT_FRIEND_SEND_HELLO" | "SMT_FRIEND_RECEIVE_HELLO")) { return None; }
            let id = model.me.snapshot()["gameId"].clone();
            let light = move |dispatch: &mut Dispatch, operation: i32| packet::send(dispatch, "S_USER_EFFECT", 1, json!({"target": id, "source": 0, "circle": 2, "operation": operation})).map(drop);
            let _ = light(dispatch, 1);
            let _ = timers.clone().timer(&me, 10_000, None, move |_, dispatch, _| light(dispatch, 2));
            None
        })?;
    }
    let (to, commands, lines) = (host.clone(), runtime.clone(), chat.clone());
    let poll = move |dispatch: &mut Dispatch| -> Result<()> {
        if to.session.load(Ordering::Relaxed) != session { return Ok(()); }
        to.answers();
        let actions = std::mem::take(&mut *to.outgoing.lock().unwrap());
        for action in actions {
            let what = format!("{action:?}");
            if to.debug.load(Ordering::Relaxed) { lines.log(&format!("[TCC] Sending {what}")); }
            if let Err(error) = send(dispatch, &commands, action) { commands.record_error(format!("[TCC] {what}: {error:#}")); }
        }
        Ok(())
    };
    Ok(Port {
        owner: owner.clone(), settings: None, save: false,
        cleanup: Some(Arc::new(move || {
            // A newer connection may already have taken over.
            if host.session.load(Ordering::Acquire) != session { return; }
            host.game.store(0, Ordering::Release);
            *host.queries.lock().unwrap() = None;
            host.call(|t| { toolbox_tcc::interop::firebase::unregister_all(t); game::disconnect(t); t.save_all(); });
        })),
        poll: Some(Arc::new(poll)), save_state: None, restore_state: None,
    })
}
/// TCC's own files: settings, characters, skill layouts and the downloaded tables.
pub fn folder(root: &Path) -> PathBuf { root.join("modules").join(ID) }

/// Send what a click in TCC's windows asks of the game (`rpc-handler.js`).
fn send(dispatch: &mut Dispatch, runtime: &Runtime, action: GameAction) -> Result<()> {
    use GameAction as A;
    let (name, version, data) = match action {
        A::RequestPartyInfo { player_id, .. } => ("C_REQUEST_PARTY_INFO", 2, json!({"playerId": player_id})),
        A::ApplyToGroup { player_id, .. } => ("C_APPLY_PARTY", 1, json!({"playerId": player_id})),
        A::FriendUser { name, message } => ("C_ADD_FRIEND", 1, json!({"name": name, "message": message})),
        A::UnfriendUser { name } => ("C_DELETE_FRIEND", 1, json!({"name": name})),
        A::UnfriendUserById { player_id } => ("C_DELETE_FRIEND", 2, json!({"playerId": player_id})),
        A::BlockUser { name, .. } => ("C_BLOCK_USER", 1, json!({"name": name})),
        A::UnblockUser { name } => ("C_REMOVE_BLOCKED_USER", 1, json!({"name": name})),
        A::SetInvitePower { server_id, player_id, can_invite } => ("C_CHANGE_PARTY_MEMBER_AUTHORITY", 1, json!({"serverId": server_id, "playerId": player_id, "canInvite": can_invite})),
        A::DelegateLeader { server_id, player_id } => ("C_CHANGE_PARTY_MANAGER", 2, json!({"serverId": server_id, "playerId": player_id})),
        A::KickUser { server_id, player_id } => ("C_BAN_PARTY_MEMBER", 1, json!({"serverId": server_id, "playerId": player_id})),
        A::InspectUser { name, .. } => ("C_REQUEST_USER_PAPERDOLL_INFO", 3, json!({"name": name, "zoom": false})),
        A::InspectUserByGameId { game_id } => ("C_REQUEST_USER_PAPERDOLL_INFO_WITH_GAMEID", 3, json!({"gameId": game_id.to_string()})),
        A::GroupInviteUser { name, raid } => ("C_REQUEST_CONTRACT", 1, json!({"type": 4, "name": name, "data": [u8::from(raid)]})),
        A::GuildInviteUser { name } => ("C_INVITE_USER_TO_GUILD", 1, json!({"name": name})),
        A::AcceptBrokerOffer { player_id, listing_id } => {
            let mut data = [0u8; 30];
            data[..4].copy_from_slice(&player_id.to_le_bytes());
            data[4..8].copy_from_slice(&listing_id.to_le_bytes());
            ("C_REQUEST_CONTRACT", 1, json!({"type": 35, "data": data.to_vec()}))
        }
        A::DeclineBrokerOffer { player_id, listing_id } => ("C_TRADE_BROKER_REJECT_SUGGEST", 1, json!({"playerId": player_id, "listing": listing_id})),
        A::DeclineUserGroupApply { player_id, .. } => ("C_PARTY_APPLICATION_DENIED", 1, json!({"pid": player_id})),
        A::PublicizeListing => ("C_REQUEST_PARTY_MATCH_LINK", 1, json!({})),
        A::RemoveListing => ("C_UNREGISTER_PARTY_INFO", 1, json!({"unk1": 20, "minLevel": 1, "maxLevel": 65, "unk3": 3})),
        A::RequestListings { min_level, max_level } => {
            packet::send(dispatch, "C_PARTY_MATCH_WINDOW_CLOSED", 1, json!({}))?;
            ("C_REQUEST_PARTY_MATCH_INFO", 1, json!({"minlvl": min_level.min(max_level).max(1), "maxlvl": max_level, "unk2": 3}))
        }
        A::RequestListingsPage { page } => ("C_REQUEST_PARTY_MATCH_INFO_PAGE", 1, json!({"page": page, "unk1": 3})),
        A::AskInteractive { server_id, name } => ("C_ASK_INTERACTIVE", 2, json!({"unk": 1, "serverId": server_id, "name": name})),
        A::RequestExTooltip { item_uid, owner } => ("C_SHOW_ITEM_TOOLTIP_EX", 4, json!({"type": 17, "dbid": item_uid.to_string(), "owner": {"playerId": u32::MAX, "name": owner}})),
        A::RequestNonDbItemInfo { item_id } => ("C_REQUEST_NONDB_ITEM_INFO", 2, json!({"item": item_id})),
        A::RegisterListing { message, raid } => ("C_REGISTER_PARTY_INFO", 1, json!({"isRaid": raid, "message": message})),
        A::DisbandGroup => ("C_DISMISS_PARTY", 1, json!({})),
        A::LeaveGroup => ("C_LEAVE_PARTY", 1, json!({})),
        A::RequestListingCandidates => ("C_REQUEST_CANDIDATE_LIST", 1, json!({})),
        A::ForceSystemMessage { message } => ("S_SYSTEM_MESSAGE", 1, json!({"message": message})),
        A::ReturnToLobby => ("C_RETURN_TO_LOBBY", 1, json!({})),
        A::ResetInstance => ("C_RESET_ALL_DUNGEON", 1, json!({})),
        A::ChatLink { data } => return link(dispatch, &data),
        A::Command(line) => {
            let args: Vec<String> = line.split_whitespace().map(str::to_owned).collect();
            return runtime.clone().execute(dispatch, &args).map(drop);
        }
    };
    packet::send(dispatch, name, version, data).map(drop)
}
