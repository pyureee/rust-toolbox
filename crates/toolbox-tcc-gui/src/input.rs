//! Keys to and from the game: TCC's shortcuts, and typing into the chat box (`KeyboardHook`, `InputInjector`).
//!
//! The shortcuts are heard by a keyboard hook on a thread of its own that exists only while the game runs and shortcuts are on.
//! Every key press of the PC passes through [`hook`], so it does next to nothing: it looks into a list only its own thread touches.
//! Only a shortcut is kept from the game, as with the original's `RegisterHotKey`; every other key goes on.
use crate::{hub::{self, Hub, Link}, native::{self, Handle}};
use futures::{channel::mpsc::{unbounded, UnboundedReceiver, UnboundedSender}, StreamExt};
use gpui::{App, Global, Task};
use std::{cell::RefCell, sync::{atomic::{AtomicBool, AtomicU32, Ordering}, mpsc, Arc, OnceLock}, time::Duration};
use toolbox_tcc::{interop::hotkeys, HotKey};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, WPARAM}, System::{LibraryLoader::GetModuleHandleW, Threading::GetCurrentThreadId},
    UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};

/// How often the list of shortcuts is compared with the settings, the open windows and the game.
const LOOK_MS: u64 = 100;

/// What to listen for, and in front of which windows.
#[derive(Clone, Debug, Default, PartialEq)]
struct Target { game: u32, windows: Vec<Handle>, keys: Vec<HotKey> }
struct Running { _following: Task<()> }
impl Global for Running {}

/// Listen for the shortcuts of the settings from now on. Call it after `hub::start`; calling it again changes nothing.
pub fn start(link: Link, cx: &mut App) {
    if cx.has_global::<Running>() || hub::is_fixture(cx) { return; }
    let following = cx.spawn(async move |cx| {
        let mut hook: Option<Hook> = None;
        loop {
            let wanted = cx.update(|cx| target(link.game(), cx));
            match (&wanted, &hook) {
                (Some(_), None) => match Hook::open() {
                    Ok((new, pressed)) => {
                        cx.update(|cx| cx.spawn(async move |cx| follow(pressed, cx).await).detach());
                        hook = Some(new);
                    }
                    // Without a thread there are no shortcuts; say so once and let the rest of TCC work.
                    Err(error) => return cx.update(|cx| hub::with(cx, |t| t.log(format!("The shortcuts don't work: {error}")))),
                },
                (None, Some(_)) => hook = None,
                _ => {}
            }
            if let (Some(target), Some(hook)) = (&wanted, &mut hook) { hook.set(target); }
            cx.background_executor().timer(Duration::from_millis(if wanted.is_some() { LOOK_MS } else { 1000 })).await;
        }
    });
    cx.set_global(Running { _following: following });
}
/// Stop listening and take the hook away.
pub fn stop(cx: &mut App) { if cx.has_global::<Running>() { cx.remove_global::<Running>(); } }

/// `None` while there is nothing to listen for at all: no game, or shortcuts switched off.
fn target(game: u32, cx: &mut App) -> Option<Target> {
    if game == 0 { return None; }
    let tcc = hub::shared(cx);
    let keys = { let t = hub::lock(&tcc); t.settings.use_hotkeys.then(|| hotkeys::active(&t))? };
    // The toolbox shares this process, so TCC's own windows are told apart by their handles.
    Some(Target { game, windows: cx.global::<Hub>().windows.values().map(|w| w.native).collect(), keys })
}
async fn follow(mut pressed: UnboundedReceiver<Result<HotKey, String>>, cx: &mut gpui::AsyncApp) {
    while let Some(message) = pressed.next().await {
        cx.update(|cx| match message {
            Ok(key) => hub::hotkey(cx, key),
            Err(error) => hub::with(cx, |t| t.log(format!("The shortcuts don't work: {error}"))),
        });
    }
}

/// The hook's thread. Dropping this ends it.
struct Hook { shared: Arc<Shared>, targets: mpsc::Sender<Target>, last: Option<Target> }
#[derive(Default)]
struct Shared { /** 0 until the thread can be reached. */ thread: AtomicU32, stop: AtomicBool }
/// Tells the hook's thread that a new list is waiting.
const NEW_TARGET: u32 = WM_APP + 1;
impl Hook {
    fn open() -> std::io::Result<(Self, UnboundedReceiver<Result<HotKey, String>>)> {
        let (shared, (targets, list), (sender, pressed)) = (Arc::new(Shared::default()), mpsc::channel(), unbounded());
        let mine = shared.clone();
        std::thread::Builder::new().name("tcc-shortcuts".into()).spawn(move || listen(&mine, list, sender))?;
        Ok((Self { shared, targets, last: None }, pressed))
    }
    fn set(&mut self, target: &Target) {
        let thread = self.shared.thread.load(Ordering::SeqCst);
        if thread == 0 || self.last.as_ref() == Some(target) || self.targets.send(target.clone()).is_err() { return; }
        // When the message can't be sent it is tried again at the next look.
        if unsafe { PostThreadMessageW(thread, NEW_TARGET, 0, 0) } != 0 { self.last = Some(target.clone()); }
    }
}
impl Drop for Hook {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::SeqCst);
        let thread = self.shared.thread.load(Ordering::SeqCst);
        if thread != 0 { unsafe { PostThreadMessageW(thread, WM_QUIT, 0, 0); } }
    }
}

/// What the hook knows. Only its own thread ever sees it, so nothing has to be locked.
struct Ears { target: Target, /** By key code, so that ordinary keys need one look. */ known: [bool; 256], held: [bool; 256], pressed: UnboundedSender<Result<HotKey, String>> }
thread_local! { static EARS: RefCell<Option<Ears>> = const { RefCell::new(None) }; }

fn listen(shared: &Shared, targets: mpsc::Receiver<Target>, pressed: UnboundedSender<Result<HotKey, String>>) {
    let mut message: MSG = unsafe { std::mem::zeroed() };
    // The first look at the messages makes the queue others can post to.
    unsafe { PeekMessageW(&mut message, std::ptr::null_mut(), 0, 0, PM_NOREMOVE); }
    let failed = pressed.clone();
    EARS.set(Some(Ears { target: Target::default(), known: [false; 256], held: [false; 256], pressed }));
    let hook = unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(hook), GetModuleHandleW(std::ptr::null()), 0) };
    if hook.is_null() {
        let _ = failed.unbounded_send(Err(std::io::Error::last_os_error().to_string()));
        EARS.set(None);
        return;
    }
    shared.thread.store(unsafe { GetCurrentThreadId() }, Ordering::SeqCst);
    while !shared.stop.load(Ordering::SeqCst) && unsafe { GetMessageW(&mut message, std::ptr::null_mut(), 0, 0) } > 0 {
        if message.message == NEW_TARGET && message.hwnd.is_null() {
            EARS.with_borrow_mut(|ears| if let (Some(ears), Some(target)) = (ears, targets.try_iter().last()) { ears.listen_for(target); });
        } else { unsafe { DispatchMessageW(&message); } }
    }
    unsafe { UnhookWindowsHookEx(hook); }
    EARS.set(None);
}
impl Ears {
    fn listen_for(&mut self, target: Target) {
        self.known = [false; 256];
        for key in &target.keys { if let Some(known) = self.known.get_mut(key.key as usize) { *known = true; } }
        self.target = target;
    }
    /// Whether to keep a key press from the game. `modifiers` and `in_front` are only asked for keys that could be a shortcut.
    fn hear(&mut self, key: usize, down: bool, modifiers: impl FnOnce() -> u32, in_front: impl FnOnce(&Target) -> bool) -> bool {
        // The rest of a shortcut's press: its repeats while held, and letting go.
        if self.held[key] { self.held[key] = down; return true; }
        if !down || !self.known[key] { return false; }
        let pressed = HotKey { key: key as u32, modifier: modifiers() };
        self.held[key] = self.target.keys.contains(&pressed) && in_front(&self.target) && self.pressed.unbounded_send(Ok(pressed)).is_ok();
        self.held[key]
    }
}
unsafe extern "system" fn hook(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        let event = &*(lparam as *const KBDLLHOOKSTRUCT);
        let down = matches!(wparam as u32, WM_KEYDOWN | WM_SYSKEYDOWN);
        let ours = event.vkCode < 256 && EARS.with(|ears| ears.try_borrow_mut().is_ok_and(|mut ears|
            ears.as_mut().is_some_and(|ears| ears.hear(event.vkCode as usize, down, modifiers, in_front))));
        if ours { return 1; }
    }
    CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam)
}
/// The modifiers held right now, as Windows itself knows them. The Windows key counts, so that Win+Ctrl+I is not Ctrl+I.
fn modifiers() -> u32 {
    let held = |key: VIRTUAL_KEY| unsafe { GetAsyncKeyState(key as i32) } < 0;
    [(VK_MENU, HotKey::ALT), (VK_CONTROL, HotKey::CONTROL), (VK_SHIFT, HotKey::SHIFT), (VK_LWIN, 8), (VK_RWIN, 8)].into_iter()
        .filter(|(key, _)| held(*key)).fold(0, |all, (_, bit)| all | bit)
}
fn in_front(target: &Target) -> bool {
    let (window, mut process) = (unsafe { GetForegroundWindow() }, 0);
    unsafe { GetWindowThreadProcessId(window, &mut process); }
    process != 0 && process == target.game || target.windows.contains(&Handle(window as isize))
}

/// One thing to do in the game's window.
enum Step { Down(usize), Up(usize), Char(u16), Wait(u64) }
/// Carry out steps one text after the other, away from the windows: they contain small pauses the game needs.
fn inject(game: u32, steps: Vec<Step>) {
    static WORK: OnceLock<Option<mpsc::Sender<(u32, Vec<Step>)>>> = OnceLock::new();
    let work = WORK.get_or_init(|| {
        let (sender, work) = mpsc::channel::<(u32, Vec<Step>)>();
        let worker = std::thread::Builder::new().name("tcc-typing".into()).spawn(move || for (game, steps) in work {
            let Some(window) = native::game_window(game) else { continue };
            for step in steps {
                let (message, value) = match step {
                    Step::Wait(ms) => { std::thread::sleep(Duration::from_millis(ms)); continue; }
                    Step::Down(key) => (WM_KEYDOWN, key), Step::Up(key) => (WM_KEYUP, key), Step::Char(char) => (WM_CHAR, char as usize),
                };
                // The window is gone, or it belongs to a program with more rights: the rest would not arrive either.
                if unsafe { PostMessageW(window.0 as HWND, message, value, 0) } == 0 { break; }
            }
        });
        worker.is_ok().then_some(sender)
    });
    if let Some(work) = work { let _ = work.send((game, steps)); }
}
/// Type into the game's window as if pasted.
pub fn type_text(game: u32, text: String, enter_first: bool, enter_after: bool, _: &mut App) { inject(game, typing(&text, enter_first, enter_after)); }
fn typing(text: &str, enter_first: bool, enter_after: bool) -> Vec<Step> {
    let enter = |wanted: bool| wanted.then(|| [Step::Down(VK_RETURN as usize), Step::Wait(1), Step::Up(VK_RETURN as usize)]).into_iter().flatten();
    // The chat box needs a moment to open. Control characters would press keys, not write.
    let chars = text.chars().filter(|c| !c.is_control()).collect::<String>();
    enter(enter_first).chain([Step::Wait(100)]).chain(chars.encode_utf16().flat_map(|unit| [Step::Char(unit), Step::Wait(1)])).chain(enter(enter_after)).collect()
}
/// Press a key in the game's window, with its modifiers (`InjectHotkey`).
pub fn press(game: u32, key: HotKey, _: &mut App) {
    if key.key == 0 { return; }
    let modifiers: Vec<_> = [(HotKey::ALT, VK_LMENU), (HotKey::CONTROL, VK_LCONTROL), (HotKey::SHIFT, VK_LSHIFT)].into_iter()
        .filter(|(bit, _)| key.modifier & bit != 0).map(|(_, code)| code as usize).collect();
    let down = modifiers.iter().map(|code| Step::Down(*code)).chain([Step::Down(key.key as usize), Step::Wait(5), Step::Up(key.key as usize)]);
    inject(game, down.chain(modifiers.iter().map(|code| Step::Up(*code))).collect());
}

#[cfg(test)]
mod tests {
    use super::*;
    fn ears(keys: Vec<HotKey>) -> (Ears, UnboundedReceiver<Result<HotKey, String>>) {
        let (pressed, heard) = unbounded();
        let mut ears = Ears { target: Target::default(), known: [false; 256], held: [false; 256], pressed };
        ears.listen_for(Target { game: 1, windows: vec![], keys });
        (ears, heard)
    }
    #[test]
    fn only_shortcuts_are_kept_from_the_game() {
        let key = HotKey::new(b'I' as u32, HotKey::CONTROL);
        let (mut ears, mut heard) = ears(vec![key]);
        let i = b'I' as usize;
        assert!(!ears.hear(b'W' as usize, true, || panic!("an ordinary key costs nothing"), |_| panic!()));
        assert!(!ears.hear(i, true, || 0, |_| true), "without Ctrl it is a letter");
        assert!(!ears.hear(i, false, || 0, |_| true));
        assert!(!ears.hear(i, true, || HotKey::CONTROL | HotKey::SHIFT, |_| true));
        assert!(!ears.hear(i, true, || HotKey::CONTROL, |_| false), "another program is in front");
        assert!(ears.hear(i, true, || HotKey::CONTROL, |_| true));
        assert!(ears.hear(i, true, || HotKey::CONTROL, |_| true), "a repeat is kept too, but does nothing");
        ears.listen_for(Target::default());
        assert!(ears.hear(i, false, || 0, |_| true), "letting go belongs to the press");
        assert!(!ears.hear(i, true, || HotKey::CONTROL, |_| true));
        assert_eq!(heard.try_recv().unwrap(), Ok(key));
        assert!(heard.try_recv().is_err());
    }
    /// Puts a real hook into Windows for a moment, listening for nothing.
    #[test]
    #[ignore = "needs a desktop"]
    fn the_hook_comes_and_goes() {
        let (mut hook, mut heard) = Hook::open().unwrap();
        let shared = hook.shared.clone();
        for _ in 0..100 { if shared.thread.load(Ordering::SeqCst) != 0 { break; } std::thread::sleep(Duration::from_millis(20)); }
        assert!(shared.thread.load(Ordering::SeqCst) != 0 && heard.try_recv().is_err());
        hook.set(&Target::default());
        assert!(hook.last.is_some(), "the thread takes messages");
        drop(hook);
        // The thread held the other ends; both go away with it.
        for _ in 0..100 { if Arc::strong_count(&shared) == 1 { return; } std::thread::sleep(Duration::from_millis(20)); }
        panic!("the hook's thread is still running");
    }
    #[test]
    fn text_is_typed_between_its_enters() {
        let text = |steps: Vec<Step>| steps.into_iter().map(|step| match step {
            Step::Down(_) => "[".into(), Step::Up(_) => "]".into(), Step::Char(char) => String::from_utf16_lossy(&[char]), Step::Wait(ms) => if ms > 1 { "~".into() } else { String::new() },
        }).collect::<String>();
        assert_eq!(text(typing("/w Fo\n쿤 ", true, false)), "[]~/w Fo쿤 ");
        assert_eq!(text(typing("a", false, true)), "~a[]");
    }
}
