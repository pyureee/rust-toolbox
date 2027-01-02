//! Connects the shared state with the windows: opens and hides them, tells them to draw again,
//! and carries out what the rules ask for (`Action`).
use crate::{native::{self, Handle, Rect}, windows};
use gpui::*;
use std::{cell::Cell, collections::{BTreeMap, BTreeSet}, ops::{Deref, DerefMut}, rc::Rc, sync::{atomic::{AtomicBool, AtomicU32, Ordering}, Arc, MutexGuard}, time::{Duration, Instant}};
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

pub(crate) enum Command {
    Draw, Show, Hide, Center, Reload, Close,
    /// The mouse is over the window; `used`: and it moved lately. Comes again and again while that is so.
    MouseHere { used: bool },
    /// It isn't any more, or never was.
    MouseLeft,
}
/// Since when a window has something new to draw, and hasn't drawn it.
#[derive(Clone, Default)]
pub(crate) struct Waiting(Rc<Cell<Option<Instant>>>);
impl Waiting {
    pub fn begin(&self) { if self.0.get().is_none() { self.0.set(Some(Instant::now())); } }
    pub fn end(&self) { self.0.set(None); }
    /// It was hidden until now.
    pub fn restart(&self) { self.0.set(Some(Instant::now())); }
}
/// An open window.
#[derive(Clone)]
pub(crate) struct Entry {
    #[allow(dead_code)]
    pub handle: AnyWindowHandle,
    pub native: Handle,
    pub command: Rc<dyn Fn(Command, &mut App)>,
    /// Whether the mouse should reach this window at a screen position; `None` leaves its style alone.
    pub mouse: Option<Rc<dyn Fn(i32, i32, &Tcc) -> bool>>,
    pub waiting: Waiting,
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
    last_cursor: Option<(i32, i32, bool)>,
    mouse_moved: Instant,
    pub(crate) mouse_dirty: bool,
    /// The windows that believe the mouse is over them.
    pub(crate) hovered: BTreeSet<WindowId>,
    last_foreground: Option<bool>,
    click_through: BTreeMap<WindowId, bool>,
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
        let mut slow = Slow::new();
        loop {
            let busy = cx.update(|cx| {
                let game = link.game();
                if last_look.elapsed() > Duration::from_millis(500) { last_look = Instant::now(); look_around(game, cx); }
                if link.0.woken.swap(false, Ordering::AcqRel) { pump(cx); }
                follow_mouse(cx);
                game != 0 || !cx.global::<Hub>().windows.is_empty()
            });
            slow.did("working", cx);
            // Windows goes straight to the windows for these, so no update may be running.
            check_hover(cx);
            draw_waiting(&mut slow, cx);
            slow.did("drawing", cx);
            // With no game and no window there is nothing to follow: sleep until woken.
            let pause = cx.background_executor().timer(Duration::from_millis(if busy { 33 } else { 1000 }));
            if busy { pause.await; } else { futures::future::select(pause, link.0.wake.wait()).await; }
            slow.did("waiting for their turn", cx);
        }
    }).detach();
}
pub(crate) fn install(link: Link, fixture: bool, cx: &mut App) {
    cx.set_global(Hub { link, windows: BTreeMap::new(), resting: false, fixture, settings_page: None, screen: Rect { x: 0, y: 0, w: 1920, h: 1080 }, keep_order: 0,
        tooltip: Default::default(), last_cursor: None, mouse_moved: Instant::now(), mouse_dirty: true, hovered: BTreeSet::new(), last_foreground: None, click_through: BTreeMap::new() });
}
/// Twice a second: which window is in front, where is the game, is every window still on top.
fn look_around(game: u32, cx: &mut App) {
    let front = native::foreground_pid();
    let foreground = game != 0 && (front == game || front == native::own_pid());
    let screen = native::game_screen(game);
    let (moved, fg_changed) = {
        let hub = cx.global_mut::<Hub>();
        let moved = std::mem::replace(&mut hub.screen, screen) != screen;
        let fg_changed = std::mem::replace(&mut hub.last_foreground, Some(foreground)) != Some(foreground);
        if moved {
            hub.mouse_dirty = true;
        }
        (moved, fg_changed)
    };
    let (raise, need_pump) = {
        let tcc = shared(cx);
        let mut t = lock(&tcc);
        if fg_changed {
            t.now = t.now.max(clock());
            visibility::set_foreground(&mut t, foreground);
        }
        (visibility::visible(&t), fg_changed || t.is_dirty())
    };
    if need_pump { cx.defer(pump); }
    if moved { command_all(cx, || Command::Reload); }
    let hub = cx.global::<Hub>();
    if raise && hub.keep_order == 0 { for (id, entry) in &hub.windows { if windows::is_widget(*id) && entry.native.is_visible() { entry.native.raise(true); } } }
}
/// The gaps between a window's parts belong to the game.
fn follow_mouse(cx: &mut App) {
    let ((x, y), shown) = (native::cursor(), native::cursor_shown());
    let now = Some((x, y, shown));
    let watched: Vec<_> = {
        let hub = cx.global_mut::<Hub>();
        if hub.last_cursor != now { hub.mouse_moved = Instant::now(); }
        if !hub.windows.values().any(|w| w.mouse.is_some()) {
            hub.last_cursor = now;
            hub.mouse_dirty = false;
            return;
        }
        if !hub.mouse_dirty && hub.last_cursor == now {
            return;
        }
        hub.last_cursor = now;
        hub.mouse_dirty = false;
        hub.windows.iter().filter_map(|(&id, w)| Some((id, w.native, w.mouse.clone()?))).collect()
    };
    let tcc = shared(cx);
    let mut updates = Vec::new();
    {
        let t = lock(&tcc);
        for (id, window, mouse) in watched {
            let ours = shown && window.rect().is_some_and(|rect| rect.contains(x, y)) && mouse(x, y, &t);
            updates.push((id, window, !ours));
        }
    }
    let hub = cx.global_mut::<Hub>();
    for (id, window, click_through) in updates {
        if hub.click_through.get(&id) == Some(&click_through) { continue; }
        // It follows the mouse a little late: that is no gap. Look again once it is let go.
        if window.is_moving() { hub.mouse_dirty = true; continue; }
        hub.click_through.insert(id, click_through);
        window.style(native::Style { topmost: true, no_focus: true, click_through });
    }
}
/// Tell the windows where the mouse really is, for as long as one believes it is there. GPUI only knows what the last
/// movement over a window said, and the one that leaves it may never come: the game hides the mouse or keeps it,
/// another window comes up in between, or this one goes away.
fn check_hover(cx: &mut AsyncApp) {
    let Some((x, y, shown, used)) = cx.update(|cx| {
        let hub = cx.global::<Hub>();
        let (still, (x, y, shown)) = (hub.mouse_moved.elapsed(), hub.last_cursor?);
        (shown || !hub.hovered.is_empty()).then_some((x, y, shown, still < USED))
    }) else { return };
    let at = shown.then(|| native::window_at(x, y));
    cx.update(|cx| {
        let hub = cx.global_mut::<Hub>();
        let over = hub.windows.iter().find(|(_, window)| window.mouse.is_some() && Some(window.native) == at).map(|(&id, _)| id);
        for id in std::mem::replace(&mut hub.hovered, over.into_iter().collect()) { if over != Some(id) { command(cx, id, Command::MouseLeft); } }
        if let Some(id) = over { command(cx, id, Command::MouseHere { used }); }
    });
}
/// Nobody uses a mouse that lies still this long. The game keeps it in one place while it turns the camera.
const USED: Duration = Duration::from_secs(5);
/// How long a window may wait for its turn.
const PATIENCE: Duration = Duration::from_millis(100);
/// Draw the windows that wait too long, the longest waiting one first. Windows lets them draw from the top one down,
/// and starts at the top again whenever one there has something new. So when drawing takes long, as in a big fight,
/// the lower ones would not get a turn until it is over.
fn draw_waiting(slow: &mut Slow, cx: &mut AsyncApp) {
    let mut late: Vec<_> = cx.update(|cx| cx.global::<Hub>().windows.iter()
        .filter_map(|(&id, window)| Some((window.waiting.0.get()?, id, window.native, window.waiting.clone())))
        .filter(|(since, _, native, _)| since.elapsed() > PATIENCE && native.is_visible()).collect());
    late.sort_by_key(|(since, ..)| *since);
    let start = Instant::now();
    for (since, id, native, waiting) in late {
        // The mouse and the packets want their turn as well; the others are first the next time.
        if start.elapsed() > Duration::from_millis(50) { break; }
        native.draw();
        // There was nothing to draw after all: to the back of the queue.
        if waiting.0.get() == Some(since) { waiting.restart(); continue; }
        slow.late += 1;
        slow.longest = slow.longest.max(Some((since.elapsed(), id)));
    }
}
/// Lines for the log when the windows don't keep up, to find out why on PCs where that happens.
struct Slow { step: Instant, minute: Instant, late: u32, longest: Option<(Duration, WindowId)>, told: bool }
impl Slow {
    fn new() -> Self { Self { step: Instant::now(), minute: Instant::now(), late: 0, longest: None, told: false } }
    /// A step of the loop is over: was it much too long?
    fn did(&mut self, what: &str, cx: &mut AsyncApp) {
        let took = std::mem::replace(&mut self.step, Instant::now()).elapsed();
        if took > Duration::from_secs(2) { cx.update(|cx| with(cx, |t| t.log(format!("The windows stood still for {:.1} s while {what}", took.as_secs_f32())))); }
        if self.minute.elapsed() < Duration::from_secs(60) { return; }
        let (late, longest) = (self.late, self.longest.filter(|_| self.late >= 100));
        (self.minute, self.late, self.longest) = (Instant::now(), 0, None);
        // Once for every time it gets slow.
        let Some((waited, id)) = longest else { self.told = false; return };
        if std::mem::replace(&mut self.told, true) { return; }
        cx.update(|cx| with(cx, |t| t.log(format!("Drawing the windows is slow: {late} late drawings in a minute, the longest wait was {} ms ({id:?})", waited.as_millis()))));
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
        cx.global_mut::<Hub>().mouse_dirty = true;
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
        Ok(Some(entry)) => {
            let hub = cx.global_mut::<Hub>();
            hub.windows.insert(id, entry);
            hub.click_through.remove(&id);
            hub.mouse_dirty = true;
        }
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
    if resting {
        close_all(cx);
        crate::assets::clear_icon_cache();
    }
    with(cx, |t| t.touch_all());
}
/// A window is gone for good.
pub(crate) fn forget(id: WindowId, cx: &mut App) {
    let hub = cx.global_mut::<Hub>();
    hub.windows.remove(&id);
    hub.click_through.remove(&id);
    hub.mouse_dirty = true;
}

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

#[cfg(test)]
pub(crate) mod tests;
