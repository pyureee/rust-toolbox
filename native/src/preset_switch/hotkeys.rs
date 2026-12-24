//! Keys that work in every program, registered with Windows and named like `CommandOrControl+Shift+F1`.
use std::sync::Arc;

type Pressed = Arc<dyn Fn(&str) + Send + Sync>;

/// Windows' numbers for the modifiers and the key.
fn parse(name: &str) -> Option<(u32, u32)> {
    let (mut modifiers, mut key) = (0, None);
    for part in name.split('+') {
        let part = part.to_ascii_lowercase();
        modifiers |= match part.as_str() {
            "alt" | "option" => 1,
            "control" | "ctrl" | "commandorcontrol" | "cmdorctrl" => 2,
            "altgr" => 3,
            "shift" => 4,
            "super" | "meta" | "command" | "cmd" => 8,
            _ if key.is_some() => return None,
            _ => {
                key = Some(code(&part)?);
                0
            }
        };
    }
    Some((modifiers, key?))
}
fn code(key: &str) -> Option<u32> {
    if let &[letter] = key.as_bytes() {
        let signs = [(b';', 0xba), (b'=', 0xbb), (b',', 0xbc), (b'-', 0xbd), (b'.', 0xbe), (b'/', 0xbf), (b'`', 0xc0),
            (b'[', 0xdb), (b'\\', 0xdc), (b']', 0xdd), (b'\'', 0xde)];
        let sign = signs.iter().find(|(sign, _)| *sign == letter).map(|(_, code)| *code);
        return sign.or(letter.is_ascii_alphanumeric().then_some(letter.to_ascii_uppercase().into()));
    }
    let number = |start: &str| key.strip_prefix(start)?.parse::<u32>().ok();
    if let Some(number) = number("f").filter(|number| (1..=24).contains(number)) {
        return Some(0x6f + number);
    }
    if let Some(number) = number("num").filter(|number| *number <= 9) {
        return Some(0x60 + number);
    }
    Some(match key {
        "backspace" => 0x08,
        "tab" => 0x09,
        "return" | "enter" => 0x0d,
        "capslock" => 0x14,
        "escape" | "esc" => 0x1b,
        "space" => 0x20,
        "pageup" => 0x21,
        "pagedown" => 0x22,
        "end" => 0x23,
        "home" => 0x24,
        "left" => 0x25,
        "up" => 0x26,
        "right" => 0x27,
        "down" => 0x28,
        "printscreen" => 0x2c,
        "insert" => 0x2d,
        "delete" => 0x2e,
        "nummult" => 0x6a,
        "numadd" => 0x6b,
        "numsub" => 0x6d,
        "numdec" => 0x6e,
        "numdiv" => 0x6f,
        "numlock" => 0x90,
        "scrolllock" => 0x91,
        "plus" => 0xbb,
        _ => return None,
    })
}

/// Keeps the keys until it is dropped.
pub(super) struct Hotkeys {
    #[cfg(windows)]
    thread: windows::Thread,
}
#[cfg(not(windows))]
impl Hotkeys {
    pub(super) fn start(_: Pressed) -> Option<Self> {
        None
    }
    pub(super) fn set(&self, keys: &[String]) -> Vec<String> {
        keys.to_vec()
    }
    pub(super) fn is_free(&self, _: &str) -> bool {
        false
    }
}
#[cfg(windows)]
impl Hotkeys {
    pub(super) fn start(pressed: Pressed) -> Option<Self> {
        Some(Self { thread: windows::Thread::start(pressed)? })
    }
    /// Takes these keys and lets go of the ones before. Returns the ones someone else has.
    pub(super) fn set(&self, keys: &[String]) -> Vec<String> {
        self.thread.ask(windows::Ask::Set(keys.to_vec())).unwrap_or_else(|| keys.to_vec())
    }
    pub(super) fn is_free(&self, key: &str) -> bool {
        self.thread.ask(windows::Ask::Test(key.to_owned())).is_some_and(|taken| taken.is_empty())
    }
}
#[cfg(windows)]
mod windows {
    use super::{parse, Pressed};
    use crossbeam_channel::{bounded, unbounded, Receiver, Sender};
    use std::{ptr::null_mut, thread::JoinHandle, time::Duration};
    use windows_sys::Win32::{
        System::Threading::GetCurrentThreadId,
        UI::{
            Input::KeyboardAndMouse::{RegisterHotKey, UnregisterHotKey, MOD_NOREPEAT},
            WindowsAndMessaging::{GetMessageW, PeekMessageW, PostThreadMessageW, MSG, PM_NOREMOVE, WM_APP, WM_HOTKEY, WM_QUIT},
        },
    };

    pub(super) enum Ask {
        Set(Vec<String>),
        Test(String),
    }
    /// Windows tells only the thread that registered a key.
    pub(super) struct Thread {
        id: u32,
        asks: Sender<(Ask, Sender<Vec<String>>)>,
        handle: Option<JoinHandle<()>>,
    }
    impl Thread {
        pub(super) fn start(pressed: Pressed) -> Option<Self> {
            let (asks, questions) = unbounded();
            let (ready, id) = bounded(1);
            let handle = std::thread::Builder::new()
                .name("preset-hotkeys".into())
                .spawn(move || {
                    // Makes the queue, so that nothing sent from now on is lost.
                    let mut message: MSG = unsafe { std::mem::zeroed() };
                    unsafe { PeekMessageW(&mut message, null_mut(), 0, 0, PM_NOREMOVE) };
                    let _ = ready.send(unsafe { GetCurrentThreadId() });
                    run(&questions, &pressed);
                })
                .ok()?;
            Some(Self { id: id.recv().ok()?, asks, handle: Some(handle) })
        }
        pub(super) fn ask(&self, ask: Ask) -> Option<Vec<String>> {
            let (answer, taken) = bounded(1);
            self.asks.send((ask, answer)).ok()?;
            unsafe { PostThreadMessageW(self.id, WM_APP, 0, 0) };
            taken.recv_timeout(Duration::from_secs(1)).ok()
        }
    }
    impl Drop for Thread {
        fn drop(&mut self) {
            unsafe { PostThreadMessageW(self.id, WM_QUIT, 0, 0) };
            if let Some(handle) = self.handle.take() {
                let _ = handle.join();
            }
        }
    }
    fn take(id: i32, key: &str) -> bool {
        parse(key).is_some_and(|(modifiers, key)| unsafe {
            RegisterHotKey(null_mut(), id, modifiers | MOD_NOREPEAT, key) != 0
        })
    }
    fn let_go(id: i32) {
        unsafe { UnregisterHotKey(null_mut(), id) };
    }
    fn run(questions: &Receiver<(Ask, Sender<Vec<String>>)>, pressed: &Pressed) {
        let mut keys: Vec<(i32, String)> = Vec::new();
        let mut message: MSG = unsafe { std::mem::zeroed() };
        while unsafe { GetMessageW(&mut message, null_mut(), 0, 0) } > 0 {
            if message.message == WM_HOTKEY {
                if let Some((_, key)) = keys.iter().find(|(id, _)| *id as usize == message.wParam) {
                    pressed(key);
                }
            }
            for (ask, answer) in questions.try_iter() {
                let mut taken = Vec::new();
                match ask {
                    Ask::Set(new) => {
                        for (id, _) in keys.drain(..) {
                            let_go(id);
                        }
                        for (id, key) in (1..).zip(new) {
                            if take(id, &key) { keys.push((id, key)) } else { taken.push(key) }
                        }
                    }
                    Ask::Test(key) if keys.iter().any(|(_, own)| *own == key) => {}
                    Ask::Test(key) => {
                        if take(0, &key) { let_go(0) } else { taken.push(key) }
                    }
                }
                let _ = answer.send(taken);
            }
        }
        for (id, _) in keys {
            let_go(id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_read_like_electron_reads_them() {
        for (name, code) in [
            ("F1", Some((0, 0x70))), ("CommandOrControl+Shift+a", Some((6, 0x41))), ("Alt+num5", Some((1, 0x65))),
            ("Ctrl+PageUp", Some((2, 0x21))), ("Super+9", Some((8, 0x39))), ("F25", None), ("Ctrl", None), ("A+B", None), ("", None),
        ] {
            assert_eq!(parse(name), code, "{name}");
        }
    }
}
