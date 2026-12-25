//! Connects the shared state with the windows: opens and hides them, tells them to draw again,
//! and carries out what the rules ask for (`Action`).
use crate::{native::{self, Handle, Rect}, windows};
use gpui::*;
use std::{cell::Cell, collections::BTreeMap, ops::{Deref, DerefMut}, rc::Rc, sync::{atomic::{AtomicBool, AtomicU32, Ordering}, Arc, MutexGuard}, time::{Duration, Instant}};
use toolbox_tcc::{actions::UiAction, visibility, Action, Event, HotKey, Shared, Tcc, WindowId};

/// The way from the packet side to the windows. Cheap to copy and usable from any thread.
#[derive(Clone)]
pub struct Link(Arc<LinkInner>);
struct LinkInner { tcc: Shared, woken: AtomicBool, wake: async_flag::Flag, game_pid: AtomicU32, carry_out: Box<dyn Fn(Action) + Send + Sync> }
/// A flag a task can wait for.
mod async_flag {
    use std::sync::Mutex;
    #[derive(Default)]
    pub struct Flag(Mutex<Option<futures::channel::oneshot::Sender<()>>>);
    impl Flag {
        pub fn raise(&self) { if let Some(waiting) = self.0.lock().unwrap().take() { let _ = waiting.send(()); } }
        pub fn wait(&self) -> futures::channel::oneshot::Receiver<()> {
            let (sender, receiver) = futures::channel::oneshot::channel();
            *self.0.lock().unwrap() = Some(sender);
            receiver
        }
    }
}
impl Link {
    /// `carry_out` gets everything that is not for the windows: game actions, web requests, queries and log lines.
    pub fn new(tcc: Shared, carry_out: impl Fn(Action) + Send + Sync + 'static) -> Self {
        Self(Arc::new(LinkInner { tcc, woken: AtomicBool::new(false), wake: Default::default(), game_pid: AtomicU32::new(0), carry_out: Box::new(carry_out) }))
    }
    pub fn tcc(&self) -> &Shared { &self.0.tcc }
    /// Something changed: let the windows look. Many calls in a row count as one.
    pub fn wake(&self) { if !self.0.woken.swap(true, Ordering::AcqRel) { self.0.wake.raise(); } }
    /// The process whose window TCC sits on; 0 when TCC has no game.
    pub fn set_game(&self, pid: u32) { self.0.game_pid.store(pid, Ordering::Release); self.wake(); }
    pub fn game(&self) -> u32 { self.0.game_pid.load(Ordering::Acquire) }
    /// Hand on what the rules left to do, except for the windows' part, which stays for them.
    pub fn carry_out(&self, t: &mut Tcc) {
        for action in t.take_actions() { if let Action::Ui(_) = action { t.act(action) } else { (self.0.carry_out)(action) } }
    }
}

pub(crate) enum Command { Draw, Show, Hide, Center, Reload, Close }
/// An open window.
#[derive(Clone)]
pub(crate) struct Entry {
    #[allow(dead_code)]
    pub handle: AnyWindowHandle,
    pub native: Handle,
    pub command: Rc<dyn Fn(Command, &mut App)>,
    /// Whether the mouse should reach this window at a screen position; `None` leaves its style alone.
    pub mouse: Option<Rc<dyn Fn(i32, i32, &Tcc) -> bool>>,
}
pub struct Hub {
    link: Link,
    pub(crate) windows: BTreeMap<WindowId, Entry>,
    /// The toolbox is stopped: no window of the game comes up, even if a game is still there.
    resting: bool,
    /// Drawing into a picture: no real windows, no Windows calls.
    pub(crate) fixture: bool,
    /// The page the settings should open at.
    pub settings_page: Option<usize>,
    screen: Rect,
    /// Counts tooltips, menus and lists that must stay above; meanwhile nothing else is raised.
    pub(crate) keep_order: usize,
    pub(crate) tooltip: crate::tooltip::State,
}
impl Global for Hub {}

thread_local! { static LOCKED: Cell<bool> = const { Cell::new(false) }; }
/// The locked state. Never lock twice on one thread: pass `t` along instead.
pub struct Locked<'a>(MutexGuard<'a, Tcc>);
impl Deref for Locked<'_> { type Target = Tcc; fn deref(&self) -> &Tcc { &self.0 } }
impl DerefMut for Locked<'_> { fn deref_mut(&mut self) -> &mut Tcc { &mut self.0 } }
impl Drop for Locked<'_> { fn drop(&mut self) { LOCKED.set(false); } }
pub fn lock(tcc: &Shared) -> Locked<'_> {
    assert!(!LOCKED.replace(true), "TCC's state is already locked here: use the `t` you were given");
    Locked(tcc.lock())
}
pub fn shared(cx: &App) -> Shared { cx.global::<Hub>().link.tcc().clone() }
pub fn is_fixture(cx: &App) -> bool { cx.global::<Hub>().fixture }
pub fn screen(cx: &App) -> Rect { cx.global::<Hub>().screen }
/// Work on the state from a click or a timer, then let everything follow from it.
/// Not for `render`: that already has `t`.
pub fn with<R>(cx: &mut App, change: impl FnOnce(&mut Tcc) -> R) -> R {
    let tcc = shared(cx);
    let result = {
        let mut t = lock(&tcc);
        t.now = t.now.max(clock());
        change(&mut t)
    };
    // The click may be inside a window's own update; look after the windows once it is over.
    cx.defer(pump);
    result
}
pub fn clock() -> i64 { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |time| time.as_millis() as i64) }
/// Draw a window again soon.
pub fn redraw(cx: &mut App, id: WindowId) { with(cx, |t| t.touch(id)); }

/// Start TCC's windows. Call once; they follow the link from then on.
pub fn start(link: Link, cx: &mut App) {
    let _ = cx.text_system().add_fonts(crate::assets::fonts());
    install(link.clone(), false, cx);
    if with(cx, |t| t.settings.high_priority) { crate::windows::settings::apply_priority(true); }
    cx.spawn(async move |cx| {
        let mut last_look = Instant::now() - Duration::from_secs(9);
        loop {
            let busy = cx.update(|cx| {
                let game = link.game();
                if last_look.elapsed() > Duration::from_millis(500) { last_look = Instant::now(); look_around(game, cx); }
                if link.0.woken.swap(false, Ordering::AcqRel) { pump(cx); }
                follow_mouse(cx);
                game != 0 || !cx.global::<Hub>().windows.is_empty()
            });
            // With no game and no window there is nothing to follow: sleep until woken.
            let pause = cx.background_executor().timer(Duration::from_millis(if busy { 33 } else { 1000 }));
            if busy { pause.await; } else { futures::future::select(pause, link.0.wake.wait()).await; }
        }
    }).detach();
}
pub(crate) fn install(link: Link, fixture: bool, cx: &mut App) {
    cx.set_global(Hub { link, windows: BTreeMap::new(), resting: false, fixture, settings_page: None, screen: Rect { x: 0, y: 0, w: 1920, h: 1080 }, keep_order: 0,
        tooltip: Default::default() });
}
/// Twice a second: which window is in front, where is the game, is every window still on top.
fn look_around(game: u32, cx: &mut App) {
    let front = native::foreground_pid();
    let foreground = game != 0 && (front == game || front == native::own_pid());
    let screen = native::game_screen(game);
    let moved = std::mem::replace(&mut cx.global_mut::<Hub>().screen, screen) != screen;
    let raise = with(cx, |t| {
        visibility::set_foreground(t, foreground);
        visibility::visible(t)
    });
    if moved { command_all(cx, || Command::Reload); }
    let hub = cx.global::<Hub>();
    if raise && hub.keep_order == 0 { for (id, entry) in &hub.windows { if windows::is_widget(*id) && entry.native.is_visible() { entry.native.raise(true); } } }
}
/// The gaps between a window's parts belong to the game.
fn follow_mouse(cx: &mut App) {
    let (x, y) = native::cursor();
    let watched: Vec<_> = cx.global::<Hub>().windows.values().filter_map(|w| Some((w.native, w.mouse.clone()?))).collect();
    if watched.is_empty() { return; }
    let tcc = shared(cx);
    let t = lock(&tcc);
    for (window, mouse) in watched {
        let ours = window.rect().is_some_and(|rect| rect.contains(x, y)) && mouse(x, y, &t);
        window.style(native::Style { topmost: true, no_focus: true, click_through: !ours });
    }
}
fn command_all(cx: &mut App, command: impl Fn() -> Command) {
    let all: Vec<_> = cx.global::<Hub>().windows.values().map(|w| w.command.clone()).collect();
    for window in all { window(command(), cx); }
}
fn command(cx: &mut App, id: WindowId, command: Command) -> bool {
    let window = cx.global::<Hub>().windows.get(&id).map(|w| w.command.clone());
    window.map(|window| window(command, cx)).is_some()
}
/// Carry out what is waiting, open or hide windows and draw the changed ones.
pub fn pump(cx: &mut App) {
    if LOCKED.get() { return; }
    let link = cx.global::<Hub>().link.clone();
    for _ in 0..16 {
        let (actions, dirty) = {
            let mut t = lock(link.tcc());
            link.carry_out(&mut t);
            (t.take_actions(), t.take_dirty())
        };
        if actions.is_empty() && dirty.as_ref().is_some_and(|d| d.is_empty()) { break; }
        for action in actions { if let Action::Ui(action) = action { ui(action, cx); } }
        match dirty {
            None => { sync_widgets(cx); command_all(cx, || Command::Draw); }
            Some(windows) => for id in windows { command(cx, id, Command::Draw); },
        }
    }
}
/// Widgets exist while they are switched on and a game is there.
fn sync_widgets(cx: &mut App) {
    if is_fixture(cx) { return; }
    let hub = cx.global::<Hub>();
    let game = !hub.resting && hub.link.game() != 0;
    let tcc = shared(cx);
    let wanted: Vec<(WindowId, bool)> = {
        let t = lock(&tcc);
        let chats = (0..t.settings.chat_windows_settings.len()).map(WindowId::Chat);
        let mut wanted: Vec<_> = WindowId::WIDGETS.iter().copied().chain(chats)
            .map(|id| (id, game && t.window(id).is_some_and(|w| w.enabled && w.visible))).collect();
        // Chat windows that were closed for good.
        wanted.extend((t.settings.chat_windows_settings.len()..32).map(|index| (WindowId::Chat(index), false)));
        wanted
    };
    for (id, wanted) in wanted {
        match (wanted, cx.global::<Hub>().windows.contains_key(&id)) {
            (true, false) => open(id, cx),
            (false, true) => { command(cx, id, Command::Close); }
            _ => {}
        }
    }
}
fn open(id: WindowId, cx: &mut App) {
    // Attach the GPU once when the first real TCC window opens (never detach/reattach in a loop).
    if !is_fixture(cx) && cx.graphical_environment().is_none() {
        let _ = cx.request_windowing(WindowingRequest::Windowed(GraphicalEnvironment::detect()));
    }
    match windows::open(id, cx) {
        Ok(Some(entry)) => { cx.global_mut::<Hub>().windows.insert(id, entry); }
        Ok(None) => {}
        Err(error) => with(cx, |t| t.log(format!("Could not open the {id:?} window: {error:#}"))),
    }
}
pub fn is_open(cx: &App, id: WindowId) -> bool { cx.global::<Hub>().windows.get(&id).is_some_and(|w| w.native.is_visible()) }
pub fn show(id: WindowId, cx: &mut App) {
    if windows::is_widget(id) { return with(cx, |t| if t.window(id).is_some_and(|w| !w.visible) { t.edit_window(id, |w, _| w.visible = true); t.edit_settings(|_| {}); }); }
    if !cx.global::<Hub>().windows.contains_key(&id) { open(id, cx); }
    command(cx, id, Command::Show);
}
pub fn hide(id: WindowId, cx: &mut App) { command(cx, id, Command::Hide); }
pub fn close_all(cx: &mut App) { command_all(cx, || Command::Close); }
/// Close every window now and keep the game's windows away until it is over, e.g. while the toolbox is stopped.
/// The player can still open the settings or the dashboard.
pub fn rest(cx: &mut App, resting: bool) {
    cx.global_mut::<Hub>().resting = resting;
    if resting { close_all(cx); }
    with(cx, |t| t.touch_all());
}
/// A window is gone for good.
pub(crate) fn forget(id: WindowId, cx: &mut App) { cx.global_mut::<Hub>().windows.remove(&id); }

fn ui(action: UiAction, cx: &mut App) {
    match action {
        UiAction::Show(id) => show(id, cx),
        UiAction::Hide(id) => hide(id, cx),
        UiAction::Toggle(id) => if is_open(cx, id) { hide(id, cx) } else { show(id, cx) },
        UiAction::SettingsPage(page) => { cx.global_mut::<Hub>().settings_page = Some(page); show(WindowId::Settings, cx); }
        UiAction::PlayerMenu => show(WindowId::PlayerMenu, cx),
        UiAction::FocusGame => if let Some(window) = native::game_window(cx.global::<Hub>().link.game()) { native::focus(window) },
        UiAction::TypeInGame { text, enter_first, enter_after } => crate::input::type_text(cx.global::<Hub>().link.game(), text, enter_first, enter_after, cx),
        UiAction::PressKey(key) => crate::input::press(cx.global::<Hub>().link.game(), key, cx),
        UiAction::OpenUrl(url) => if url.starts_with("https://") || url.starts_with("http://") { cx.open_url(&url) },
        UiAction::Copy(text) => cx.write_to_clipboard(ClipboardItem::new_string(text)),
        UiAction::ResetPositions => command_all(cx, || Command::Center),
        UiAction::ReloadPositions => command_all(cx, || Command::Reload),
        UiAction::Refresh => command_all(cx, || Command::Draw),
        UiAction::Restart => { close_all(cx); cx.defer(|cx| { with(cx, |t| t.touch_all()); }); }
    }
}
/// A shortcut was pressed while the game (or TCC) was in front.
pub fn hotkey(cx: &mut App, key: HotKey) { with(cx, |t| t.event(Event::HotKey(key))); }
