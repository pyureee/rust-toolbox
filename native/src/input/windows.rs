use super::*;
use crossbeam_channel::{bounded, Receiver, Sender};
use std::{
    cell::RefCell,
    collections::BTreeMap,
    ptr,
    sync::{
        atomic::{AtomicBool, Ordering},
        Mutex,
    },
    thread::{self, JoinHandle},
};
use windows_sys::Win32::{
    Foundation::{LPARAM, LRESULT, WPARAM},
    System::{LibraryLoader::GetModuleHandleW, Threading::GetCurrentThreadId},
    UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};
const MARKER: usize = 0x54425253;
struct Shared {
    pid: u32,
    closed: AtomicBool,
    physical: Mutex<[bool; 256]>,
    owned: Mutex<BTreeMap<u16, Key>>,
    delivery: Mutex<()>,
    global_control: Mutex<Option<Binding>>,
    chat_open: Mutex<Option<Arc<AtomicBool>>>,
    sender: Sender<(Option<u64>, Event)>,
    wake: WakeSlot,
}
struct Context {
    shared: Arc<Shared>,
}
thread_local! {static CONTEXT:RefCell<Option<Context>>=const{RefCell::new(None)};}
fn focus(pid: u32) -> bool {
    let mut foreground = 0;
    unsafe {
        GetWindowThreadProcessId(GetForegroundWindow(), &mut foreground);
    };
    pid != 0 && foreground == pid
}
fn modifiers(keys: &[bool; 256]) -> u8 {
    let mut modifiers = 0;
    if keys[16] || keys[160] || keys[161] {
        modifiers |= SHIFT;
    }
    if keys[17] || keys[162] || keys[163] {
        modifiers |= CTRL;
    }
    if keys[18] || keys[164] || keys[165] {
        modifiers |= ALT;
    }
    modifiers
}
fn deliver(shared: &Shared, code: u16, down: bool) {
    if shared.closed.load(Ordering::Acquire) {
        return;
    }
    let (modifiers, repeat) = {
        let mut keys = shared.physical.lock().unwrap();
        let repeat = code < 256 && keys[usize::from(code)] && down;
        if code < 256 {
            keys[usize::from(code)] = down;
        }
        (modifiers(&keys), repeat)
    };
    let focused = focus(shared.pid);
    let event = Event {
        code,
        down,
        modifiers,
        focused,
        repeat,
    };
    if matches!(code, 13 | 27) {
        if let Some(open) = shared.chat_open.lock().unwrap().as_ref() {
            observe_chat_key(open, &event);
        }
    }
    if !observes(&event, shared.global_control.lock().unwrap().as_ref()) {
        return;
    }
    // Timestamp before the wake, so events drained together retain their spacing.
    let at = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .map(|t| t.as_millis() as u64);
    if shared.sender.try_send((at, event)).is_ok() {
        if let Some(wake) = shared.wake.lock().unwrap().clone() {
            wake();
        }
    }
}
unsafe extern "system" fn keyboard(code: i32, message: WPARAM, data: LPARAM) -> LRESULT {
    if code >= 0 {
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let event = unsafe { &*(data as *const KBDLLHOOKSTRUCT) };
            if event.flags & LLKHF_INJECTED == 0 && event.dwExtraInfo != MARKER {
                CONTEXT.with(|context| {
                    if let Ok(context) = context.try_borrow() {
                        if let Some(context) = context.as_ref() {
                            let down = matches!(message as u32, WM_KEYDOWN | WM_SYSKEYDOWN);
                            if down || matches!(message as u32, WM_KEYUP | WM_SYSKEYUP) {
                                deliver(&context.shared, event.vkCode as u16, down);
                            }
                        }
                    }
                });
            }
        }));
    }
    unsafe { CallNextHookEx(ptr::null_mut(), code, message, data) }
}
unsafe extern "system" fn mouse(code: i32, message: WPARAM, data: LPARAM) -> LRESULT {
    if code >= 0 {
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let event = unsafe { &*(data as *const MSLLHOOKSTRUCT) };
            if event.flags & LLMHF_INJECTED == 0 && event.dwExtraInfo != MARKER {
                let action = match message as u32 {
                    WM_LBUTTONDOWN => Some((1, true)),
                    WM_LBUTTONUP => Some((1, false)),
                    WM_RBUTTONDOWN => Some((2, true)),
                    WM_RBUTTONUP => Some((2, false)),
                    WM_MBUTTONDOWN => Some((4, true)),
                    WM_MBUTTONUP => Some((4, false)),
                    WM_XBUTTONDOWN => Some((if event.mouseData >> 16 == 1 { 5 } else { 6 }, true)),
                    WM_XBUTTONUP => Some((if event.mouseData >> 16 == 1 { 5 } else { 6 }, false)),
                    WM_MOUSEWHEEL => Some((
                        if (event.mouseData >> 16) as i16 > 0 {
                            256
                        } else {
                            257
                        },
                        true,
                    )),
                    WM_MOUSEHWHEEL => Some((
                        if (event.mouseData >> 16) as i16 > 0 {
                            259
                        } else {
                            258
                        },
                        true,
                    )),
                    _ => None,
                };
                if let Some((key, down)) = action {
                    CONTEXT.with(|context| {
                        if let Ok(context) = context.try_borrow() {
                            if let Some(context) = context.as_ref() {
                                deliver(&context.shared, key, down);
                            }
                        }
                    });
                }
            }
        }));
    }
    unsafe { CallNextHookEx(ptr::null_mut(), code, message, data) }
}
pub(super) fn encode(stroke: &Stroke) -> INPUT {
    let code = stroke.key.code;
    if matches!(code, 1 | 2 | 4 | 5 | 6 | 256..=259) {
        let (flags, data) = match code {
            1 => (
                if stroke.down {
                    MOUSEEVENTF_LEFTDOWN
                } else {
                    MOUSEEVENTF_LEFTUP
                },
                0,
            ),
            2 => (
                if stroke.down {
                    MOUSEEVENTF_RIGHTDOWN
                } else {
                    MOUSEEVENTF_RIGHTUP
                },
                0,
            ),
            4 => (
                if stroke.down {
                    MOUSEEVENTF_MIDDLEDOWN
                } else {
                    MOUSEEVENTF_MIDDLEUP
                },
                0,
            ),
            5 | 6 => (
                if stroke.down {
                    MOUSEEVENTF_XDOWN
                } else {
                    MOUSEEVENTF_XUP
                },
                if code == 5 { 1 } else { 2 },
            ),
            256 | 257 => (
                MOUSEEVENTF_WHEEL,
                if code == 256 { 120 } else { (-120i32) as u32 },
            ),
            _ => (
                MOUSEEVENTF_HWHEEL,
                if code == 259 { 120 } else { (-120i32) as u32 },
            ),
        };
        INPUT {
            r#type: INPUT_MOUSE,
            Anonymous: INPUT_0 {
                mi: MOUSEINPUT {
                    dx: 0,
                    dy: 0,
                    mouseData: data,
                    dwFlags: flags,
                    time: 0,
                    dwExtraInfo: MARKER,
                },
            },
        }
    } else {
        let mut flags = if stroke.down { 0 } else { KEYEVENTF_KEYUP };
        if stroke.key.extended {
            flags |= KEYEVENTF_EXTENDEDKEY;
        }
        if stroke.key.scan != 0 {
            flags |= KEYEVENTF_SCANCODE;
        }
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: if stroke.key.scan != 0 { 0 } else { code },
                    wScan: stroke.key.scan & 255,
                    dwFlags: flags,
                    time: 0,
                    dwExtraInfo: MARKER,
                },
            },
        }
    }
}
struct SessionImpl {
    shared: Arc<Shared>,
    events: Receiver<(Option<u64>, Event)>,
    thread: u32,
    worker: Mutex<Option<JoinHandle<()>>>,
    repeats: super::repeat::Worker,
}
impl Shared {
    fn emit(&self, strokes: &[Stroke]) -> Result<()> {
        let strokes: Vec<_> = strokes
            .iter()
            .filter(|stroke| stroke.down || stroke.key.code < 256)
            .cloned()
            .collect();
        let inputs: Vec<_> = strokes.iter().map(encode).collect();
        let sent = unsafe {
            SendInput(
                inputs.len() as u32,
                inputs.as_ptr(),
                std::mem::size_of::<INPUT>() as i32,
            )
        } as usize;
        {
            let mut owned = self.owned.lock().unwrap();
            for stroke in strokes.iter().take(sent) {
                if stroke.down && stroke.key.code < 256 {
                    owned.insert(stroke.key.code, stroke.key.clone());
                } else {
                    owned.remove(&stroke.key.code);
                }
            }
        }
        ensure!(
            sent == inputs.len(),
            "Sending native input failed: {}",
            std::io::Error::last_os_error()
        );
        Ok(())
    }
    fn release(&self) {
        let _delivery = self.delivery.lock().unwrap();
        self.release_locked();
    }
    fn release_locked(&self) {
        let keys = std::mem::take(&mut *self.owned.lock().unwrap());
        let physical = *self.physical.lock().unwrap();
        let up: Vec<_> = keys
            .into_values()
            .filter(|key| !physical[usize::from(key.code)])
            .map(|key| Stroke { key, down: false })
            .collect();
        if !up.is_empty() {
            let _ = self.emit(&up);
        }
    }
    fn send(&self, binding: &Binding, gesture: Gesture) -> Result<bool> {
        let _delivery = self.delivery.lock().unwrap();
        if self.closed.load(Ordering::Acquire) || !focus(self.pid) {
            return Ok(false);
        }
        let mask = modifiers(&self.physical.lock().unwrap());
        if let Err(error) = self.emit(&chord(binding, gesture, mask)) {
            self.release_locked();
            return Err(error);
        }
        Ok(true)
    }
}
impl Session for SessionImpl {
    fn poll(&self) -> Vec<Event> {
        if !self.focused() {
            self.shared.release();
        }
        self.events.try_iter().map(|(_, event)| event).collect()
    }
    fn poll_timed(&self) -> Vec<(Option<u64>, Event)> {
        if !self.focused() {
            self.shared.release();
        }
        self.events.try_iter().collect()
    }
    fn send(&self, binding: &Binding, gesture: Gesture) -> Result<bool> {
        self.shared.send(binding, gesture)
    }
    fn physical_down(&self, key: u16) -> bool {
        key < 256 && self.shared.physical.lock().unwrap()[usize::from(key)]
    }
    fn focused(&self) -> bool {
        focus(self.shared.pid)
    }
    fn set_global_control(&self, binding: Binding) {
        *self.shared.global_control.lock().unwrap() = Some(binding);
    }
    fn observe_chat(&self, open: Arc<AtomicBool>) -> bool {
        *self.shared.chat_open.lock().unwrap() = Some(open);
        true
    }
    fn start_repeat(&self, request: RepeatRequest) -> Result<bool> {
        self.repeats.start(request)?;
        Ok(true)
    }
    fn close(&self) {
        if !self.shared.closed.swap(true, Ordering::AcqRel) {
            self.repeats.close();
            self.shared.release();
            unsafe {
                PostThreadMessageW(self.thread, WM_QUIT, 0, 0);
            }
        }
        if let Some(worker) = self.worker.lock().unwrap().take() {
            let _ = worker.join();
        }
    }
}
impl Drop for SessionImpl {
    fn drop(&mut self) {
        self.close();
    }
}
pub(super) fn open(pid: u32, wake: WakeSlot) -> Result<Arc<dyn Session>> {
    ensure!(
        pid != 0 && pid != std::process::id(),
        "A game-client PID is required for native input"
    );
    let (sender, events) = bounded(512);
    let shared = Arc::new(Shared {
        pid,
        closed: AtomicBool::new(false),
        physical: Mutex::new([false; 256]),
        owned: Mutex::new(BTreeMap::new()),
        delivery: Mutex::new(()),
        global_control: Mutex::new(None),
        chat_open: Mutex::new(None),
        sender,
        wake,
    });
    let context = shared.clone();
    let (ready, started) = bounded(1);
    let worker = thread::Builder::new()
        .name("native-game-input".into())
        .spawn(move || {
            unsafe {
                use windows_sys::Win32::System::Threading::{
                    GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_ABOVE_NORMAL,
                };
                let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_ABOVE_NORMAL);
            }
            let mut message = MSG::default();
            unsafe {
                PeekMessageW(&mut message, ptr::null_mut(), 0, 0, PM_NOREMOVE);
            }
            let module = unsafe { GetModuleHandleW(ptr::null()) };
            let keyboard = unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard), module, 0) };
            if keyboard.is_null() {
                let _ = ready.send(Err(std::io::Error::last_os_error().to_string()));
                return;
            }
            let mouse = unsafe { SetWindowsHookExW(WH_MOUSE_LL, Some(mouse), module, 0) };
            if mouse.is_null() {
                unsafe {
                    UnhookWindowsHookEx(keyboard);
                }
                let _ = ready.send(Err(std::io::Error::last_os_error().to_string()));
                return;
            }
            {
                let mut keys = context.physical.lock().unwrap();
                for code in 0..256 {
                    keys[code] = unsafe { GetAsyncKeyState(code as i32) } < 0;
                }
            }
            CONTEXT.with(|slot| *slot.borrow_mut() = Some(Context { shared: context }));
            let id = unsafe { GetCurrentThreadId() };
            let _ = ready.send(Ok(id));
            while unsafe { GetMessageW(&mut message, ptr::null_mut(), 0, 0) } > 0 {
                unsafe {
                    TranslateMessage(&message);
                    DispatchMessageW(&message);
                }
            }
            unsafe {
                UnhookWindowsHookEx(mouse);
                UnhookWindowsHookEx(keyboard);
            }
            CONTEXT.with(|slot| slot.borrow_mut().take());
        })?;
    let thread = match started.recv() {
        Ok(Ok(thread)) => thread,
        other => {
            shared.closed.store(true, Ordering::Release);
            let _ = worker.join();
            anyhow::bail!(
                "Native input startup failed: {}",
                match other {
                    Ok(Err(error)) => error,
                    _ => "worker stopped".into(),
                }
            );
        }
    };
    let send = shared.clone();
    let repeats = match super::repeat::Worker::new(Arc::new(move |binding, gesture| {
        send.send(binding, gesture)
    })) {
        Ok(repeats) => repeats,
        Err(error) => {
            shared.closed.store(true, Ordering::Release);
            unsafe {
                PostThreadMessageW(thread, WM_QUIT, 0, 0);
            }
            let _ = worker.join();
            return Err(error);
        }
    };
    Ok(Arc::new(SessionImpl {
        shared,
        events,
        thread,
        worker: Mutex::new(Some(worker)),
        repeats,
    }))
}
