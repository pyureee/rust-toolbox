//! Foreground-game-only shortcuts. Ordinary keys always continue to the game;
//! configured shortcuts are consumed only after their action is queued.
use std::sync::{mpsc::Receiver, Arc, Weak};
use toolbox_native::shinra::{
    hotkeys::{Action, Hotkeys},
    Preferences,
};
#[derive(Clone, Copy)]
pub struct Invocation {
    pub pid: u32,
    pub action: Action,
}
#[derive(Default)]
struct TargetCache {
    last: std::cell::RefCell<Option<(u32, Weak<Preferences>, Hotkeys)>>,
}
impl TargetCache {
    #[allow(dead_code)]
    fn should_update(&self, pid: u32, keys: &Hotkeys) -> bool {
        if self
            .last
            .borrow()
            .as_ref()
            .is_some_and(|(last_pid, _, last)| *last_pid == pid && last == keys)
        {
            return false;
        }
        self.last.replace(Some((pid, Weak::new(), keys.clone())));
        true
    }
    fn should_update_shared(&self, pid: u32, prefs: &Arc<Preferences>) -> bool {
        let hit = self
            .last
            .borrow()
            .as_ref()
            .map(|(last_pid, last_ptr, last_keys)| {
                if *last_pid != pid {
                    0u8
                } else if last_ptr.as_ptr() == Arc::as_ptr(prefs) {
                    2u8
                } else {
                    u8::from(*last_keys == prefs.hotkeys)
                }
            });
        match hit {
            Some(2) => false,
            Some(1) => {
                if let Some((_, ptr, _)) = self.last.borrow_mut().as_mut() {
                    *ptr = Arc::downgrade(prefs);
                }
                false
            }
            _ => {
                self.last
                    .replace(Some((pid, Arc::downgrade(prefs), prefs.hotkeys.clone())));
                true
            }
        }
    }
}
pub struct Keyboard {
    #[cfg(windows)]
    inner: windows::Owner,
    target_cache: TargetCache,
    events: Receiver<Invocation>,
}
impl Keyboard {
    pub fn open() -> anyhow::Result<Self> {
        #[cfg(windows)]
        {
            let (inner, events) = windows::open()?;
            Ok(Self {
                inner,
                events,
                target_cache: TargetCache::default(),
            })
        }
        #[cfg(not(windows))]
        {
            anyhow::bail!("Meter global shortcuts require Windows")
        }
    }
    #[allow(dead_code)]
    pub fn set_target(&self, pid: u32, keys: &Hotkeys) {
        if !self.target_cache.should_update(pid, keys) {
            return;
        }
        #[cfg(windows)]
        self.inner.set(pid, keys);
        #[cfg(not(windows))]
        let _ = (pid, keys);
    }
    pub fn set_target_shared(&self, pid: u32, prefs: &Arc<Preferences>) {
        if !self.target_cache.should_update_shared(pid, prefs) {
            return;
        }
        #[cfg(windows)]
        self.inner.set(pid, &prefs.hotkeys);
        #[cfg(not(windows))]
        let _ = (pid, prefs);
    }
    pub fn poll(&self) -> Vec<Invocation> {
        self.events.try_iter().take(64).collect()
    }
}

#[cfg(test)]
mod target_cache_tests {
    use super::*;

    #[test]
    fn set_target_shared_hits_same_arc_and_invalidates_on_change() {
        let cache = TargetCache::default();
        let prefs_a = Arc::new(Preferences::default());
        assert!(cache.should_update_shared(10, &prefs_a));
        assert!(!cache.should_update_shared(10, &prefs_a));
        let prefs_same = Arc::new(Preferences::default());
        assert!(!cache.should_update_shared(10, &prefs_same));
        assert!(!cache.should_update_shared(10, &prefs_same));
        assert!(cache.should_update_shared(20, &prefs_same));
        let mut modified = Preferences::default();
        modified.hotkeys.remove_alt_enter = !modified.hotkeys.remove_alt_enter;
        let prefs_changed = Arc::new(modified);
        assert!(cache.should_update_shared(20, &prefs_changed));
        assert!(!cache.should_update_shared(20, &prefs_changed));
    }
}
#[cfg(windows)]
mod windows {
    use super::*;
    use std::{
        cell::RefCell,
        collections::{BTreeMap, BTreeSet},
        sync::{
            mpsc::{self, SyncSender},
            Arc, Mutex,
        },
        thread::{self, JoinHandle},
        time::Duration,
    };
    use windows_sys::Win32::{
        Foundation::{LPARAM, LRESULT, WPARAM},
        System::{LibraryLoader::GetModuleHandleW, Threading::GetCurrentThreadId},
        UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    };
    struct Target {
        pid: u32,
        bindings: BTreeMap<(u16, u8), Vec<Action>>,
    }
    struct Shared {
        target: Mutex<Target>,
        sender: SyncSender<Invocation>,
    }
    struct Context {
        shared: Arc<Shared>,
        physical: [bool; 256],
        consumed: [bool; 256],
    }
    thread_local! {static CONTEXT:RefCell<Option<Context>>=const{RefCell::new(None)};}
    pub(super) struct Owner {
        shared: Arc<Shared>,
        thread_id: u32,
        thread: Option<JoinHandle<()>>,
    }
    impl Owner {
        pub fn set(&self, pid: u32, keys: &Hotkeys) {
            let mut combinations = BTreeSet::new();
            for key in [
                &keys.topmost,
                &keys.paste,
                &keys.reset,
                &keys.reset_current,
                &keys.excel_save,
                &keys.click_through,
            ] {
                combinations.insert((key.code(), key.modifiers));
            }
            for copy in &keys.copies {
                combinations.insert((copy.hotkey.code(), copy.hotkey.modifiers));
            }
            if keys.remove_alt_enter {
                combinations.insert((13, 1));
                combinations.insert((13, 3));
            }
            let bindings = combinations
                .into_iter()
                .filter(|(key, _)| *key != 0)
                .map(|(key, modifiers)| ((key, modifiers), keys.actions(key, modifiers)))
                .collect();
            *self.shared.target.lock().unwrap() = Target { pid, bindings };
        }
    }
    impl Drop for Owner {
        fn drop(&mut self) {
            self.shared.target.lock().unwrap().pid = 0;
            unsafe {
                PostThreadMessageW(self.thread_id, WM_QUIT, 0, 0);
            }
            if let Some(thread) = self.thread.take() {
                let _ = thread.join();
            }
        }
    }
    pub(super) fn open() -> anyhow::Result<(Owner, Receiver<Invocation>)> {
        let (sender, events) = mpsc::sync_channel(256);
        let shared = Arc::new(Shared {
            target: Mutex::new(Target {
                pid: 0,
                bindings: BTreeMap::new(),
            }),
            sender,
        });
        let worker = shared.clone();
        let (ready, wait) = mpsc::sync_channel(1);
        let thread = thread::Builder::new()
            .name("shinra-shortcuts".into())
            .spawn(move || {
                let mut message: MSG = unsafe { std::mem::zeroed() };
                unsafe {
                    PeekMessageW(&mut message, std::ptr::null_mut(), 0, 0, PM_NOREMOVE);
                }
                let mut physical = [false; 256];
                for code in [160usize, 161, 162, 163, 164, 165, 91, 92] {
                    physical[code] = unsafe { GetAsyncKeyState(code as i32) } < 0;
                }
                CONTEXT.with(|context| {
                    *context.borrow_mut() = Some(Context {
                        shared: worker,
                        physical,
                        consumed: [false; 256],
                    })
                });
                let hook = unsafe {
                    SetWindowsHookExW(
                        WH_KEYBOARD_LL,
                        Some(callback),
                        GetModuleHandleW(std::ptr::null()),
                        0,
                    )
                };
                if hook.is_null() {
                    let _ = ready.send(Err(std::io::Error::last_os_error().to_string()));
                    CONTEXT.with(|context| context.borrow_mut().take());
                    return;
                }
                if ready.send(Ok(unsafe { GetCurrentThreadId() })).is_err() {
                    unsafe {
                        UnhookWindowsHookEx(hook);
                    }
                    CONTEXT.with(|context| context.borrow_mut().take());
                    return;
                }
                while unsafe { GetMessageW(&mut message, std::ptr::null_mut(), 0, 0) } > 0 {
                    unsafe {
                        TranslateMessage(&message);
                        DispatchMessageW(&message);
                    }
                }
                unsafe {
                    UnhookWindowsHookEx(hook);
                }
                CONTEXT.with(|context| context.borrow_mut().take());
            })?;
        let thread_id = match wait.recv_timeout(Duration::from_secs(5)) {
            Ok(Ok(id)) => id,
            Ok(Err(error)) => {
                let _ = thread.join();
                anyhow::bail!("Installing meter shortcuts: {error}")
            }
            Err(error) => {
                anyhow::bail!("Waiting for meter shortcuts: {error}")
            }
        };
        Ok((
            Owner {
                shared,
                thread_id,
                thread: Some(thread),
            },
            events,
        ))
    }
    unsafe extern "system" fn callback(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        if code < 0 {
            return unsafe { CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam) };
        }
        let down = matches!(wparam as u32, WM_KEYDOWN | WM_SYSKEYDOWN);
        let up = matches!(wparam as u32, WM_KEYUP | WM_SYSKEYUP);
        let mut consume = false;
        if down || up {
            let event = unsafe { &*(lparam as *const KBDLLHOOKSTRUCT) };
            if event.vkCode < 256 {
                CONTEXT.with(|context| {
                    let Ok(mut context) = context.try_borrow_mut() else {
                        return;
                    };
                    let Some(context) = context.as_mut() else {
                        return;
                    };
                    let key = event.vkCode as usize;
                    let physical = match event.vkCode {
                        16 => {
                            if event.scanCode == 0x36 {
                                161
                            } else {
                                160
                            }
                        }
                        17 => {
                            if event.flags & LLKHF_EXTENDED != 0 {
                                163
                            } else {
                                162
                            }
                        }
                        18 => {
                            if event.flags & LLKHF_EXTENDED != 0 {
                                165
                            } else {
                                164
                            }
                        }
                        _ => key,
                    };
                    context.physical[physical] = down;
                    let Ok(target) = context.shared.target.try_lock() else {
                        return;
                    };
                    let mut foreground = 0;
                    unsafe {
                        GetWindowThreadProcessId(GetForegroundWindow(), &mut foreground);
                    }
                    if target.pid == 0 || foreground != target.pid {
                        context.consumed[key] = false;
                        return;
                    }
                    if up {
                        consume = context.consumed[key];
                        context.consumed[key] = false;
                        return;
                    }
                    let pressed =
                        |codes: &[usize]| codes.iter().any(|code| context.physical[*code]);
                    let modifiers = u8::from(pressed(&[18, 164, 165]))
                        | u8::from(pressed(&[17, 162, 163])) * 2
                        | u8::from(pressed(&[16, 160, 161])) * 4
                        | u8::from(pressed(&[91, 92])) * 8;
                    if let Some(actions) = target.bindings.get(&(key as u16, modifiers)) {
                        for action in actions {
                            if context
                                .shared
                                .sender
                                .try_send(Invocation {
                                    pid: target.pid,
                                    action: *action,
                                })
                                .is_ok()
                            {
                                consume = true;
                            }
                        }
                        context.consumed[key] = consume;
                    } else {
                        context.consumed[key] = false;
                    }
                });
            }
        }
        if consume {
            1
        } else {
            unsafe { CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam) }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn set_target_cache_hits_and_invalidates() {
        let cache = TargetCache::default();
        let mut keys = Hotkeys::default();
        assert!(cache.should_update(1234, &keys));
        assert!(!cache.should_update(1234, &keys));
        assert!(cache.should_update(5678, &keys));
        assert!(!cache.should_update(5678, &keys));
        keys.remove_alt_enter = !keys.remove_alt_enter;
        assert!(cache.should_update(5678, &keys));
        assert!(!cache.should_update(5678, &keys));
    }
}
