//! Owned native keyboard/mouse backend. Tests inject a recorder and never
//! install hardware hooks or send input to the user's running game.

use anyhow::{ensure, Result};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    sync::{atomic::{AtomicBool, Ordering}, Arc, LazyLock, Mutex, Weak},
    time::{Duration, Instant},
};
#[cfg(any(windows, test))]
mod held;
mod repeat;
#[cfg(windows)]
mod windows;
pub use repeat::RepeatRequest;
/// Rings when there is something new.
pub type Wake = Arc<dyn Fn() + Send + Sync>;
pub type WakeSlot = Arc<Mutex<Option<Wake>>>;
type Slot = Mutex<Option<Wake>>;
pub const SHIFT: u8 = 1;
pub const CTRL: u8 = 2;
pub const ALT: u8 = 4;
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Key {
    pub code: u16,
    pub scan: u16,
    pub extended: bool,
}
impl Key {
    /// A button or the wheel of the mouse.
    pub fn is_mouse(&self) -> bool {
        matches!(self.code, 1 | 2 | 4..=6 | 256..=259)
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Binding {
    pub key: Key,
    pub name: String,
    pub modifiers: u8,
    pub prefix: String,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Gesture {
    Tap,
    Down,
    Up,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Event {
    pub code: u16,
    pub down: bool,
    pub modifiers: u8,
    pub focused: bool,
    pub repeat: bool,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stroke {
    pub key: Key,
    pub down: bool,
}
/// Which keys wait for the mouse pointer of the game. Mouse buttons always do.
#[derive(Clone)]
pub enum PointerKeys {
    /// None, so that someone who tries a repeated key in the chat box sees it repeat.
    Never,
    /// All, but not while the chat box is open, and not while Alt is held if that belongs to the
    /// player's keys: both bring the pointer too.
    Unless { chat: Arc<AtomicBool>, alt_is_used: bool },
}
pub trait Session: Send + Sync {
    fn poll(&self) -> Vec<Event>;
    /// Physical event time on the same wall clock as the PR packet log.
    /// Mock backends without timestamps use the session clock at dispatch.
    fn poll_timed(&self) -> Vec<(Option<u64>, Event)> {
        self.poll().into_iter().map(|event| (None, event)).collect()
    }
    fn send(&self, binding: &Binding, gesture: Gesture) -> Result<bool>;
    fn physical_down(&self, key: u16) -> bool;
    fn focused(&self) -> bool;
    /// Observe this control key at the Windows level even when the game (or
    /// one of its text-input windows) is not the foreground process.
    fn set_global_control(&self, _binding: Binding) {}
    /// From now on presses wait while the game shows its mouse pointer: its windows can keep
    /// what was under the pointer lit when a press comes as it moves away.
    fn wait_for_pointer(&self, _keys: PointerKeys) {}
    /// Install a hook-side chat observer, if supported by this backend.
    fn observe_chat(&self, _chat: Arc<ChatBox>) -> bool {
        false
    }
    /// Native delivery independent of packet ticks. False selects the virtual
    /// Runtime implementation used by deterministic recorder backends.
    fn start_repeat(&self, _request: RepeatRequest) -> Result<bool> {
        Ok(false)
    }
    fn close(&self);
}
/// A best guess of whether the game's chat box is open, since the game doesn't tell.
/// Enter also answers pop-ups, and a click closes the box, so keys alone can be wrong.
#[derive(Default)]
pub struct ChatBox {
    open: Arc<AtomicBool>,
    opened: Mutex<Option<Instant>>,
}
impl ChatBox {
    /// Whether it is open, for someone who looks at it by themselves.
    pub fn flag(&self) -> Arc<AtomicBool> {
        self.open.clone()
    }
    pub fn is_open(&self) -> bool {
        self.open.load(Ordering::Acquire)
    }
    pub fn close(&self) {
        self.open.store(false, Ordering::Release);
    }
    pub fn key(&self, event: &Event) {
        if !event.focused || !event.down || event.repeat {
            return;
        }
        match event.code {
            13 if event.modifiers == 0 => {
                *self.opened.lock().unwrap() = Some(Instant::now());
                self.open.fetch_xor(true, Ordering::AcqRel);
            }
            27 => self.close(),
            _ => {}
        }
    }
    /// In the chat box keys type instead of casting, so a cast means it isn't open.
    /// Skills pressed just before Enter can still arrive a moment after it.
    pub fn cast(&self) {
        if self.is_open()
            && self.opened.lock().unwrap().is_none_or(|at| at.elapsed() >= Duration::from_millis(500))
        {
            self.close();
        }
    }
}
pub fn observes(event: &Event, global_control: Option<&Binding>) -> bool {
    event.focused || global_control.is_some_and(|binding| binding.matches(event))
}
#[cfg(test)]
mod control_tests {
    use super::*;
    #[test]
    fn only_the_registered_control_bypasses_the_game_focus_filter() {
        let control = Binding::parse("down").unwrap();
        let mut event = Event {
            code: 40,
            down: true,
            modifiers: 0,
            focused: false,
            repeat: false,
        };
        assert!(observes(&event, Some(&control)));
        assert!(!observes(&event, None));
        event.modifiers = SHIFT;
        assert!(!observes(&event, Some(&control)));
        event.modifiers = 0;
        event.code = 81;
        assert!(!observes(&event, Some(&control)));
        event.focused = true;
        assert!(observes(&event, Some(&control)));
    }
}
pub trait Factory: Send + Sync {
    fn open(&self, pid: u32, wake: WakeSlot) -> Result<Arc<dyn Session>>;
    /// For someone who needs no mouse button: then the mouse is not watched at all.
    fn open_keyboard(&self, pid: u32, wake: WakeSlot) -> Result<Arc<dyn Session>> {
        self.open(pid, wake)
    }
}
static INSTEAD: LazyLock<Mutex<HashMap<usize, (Weak<Slot>, Arc<dyn Factory>)>>> = LazyLock::new(Default::default);
/// Tests give a connection a keyboard that isn't real. A connection is known by its `wake`.
#[doc(hidden)]
pub fn use_instead(wake: &WakeSlot, factory: Arc<dyn Factory>) {
    let mut instead = INSTEAD.lock().unwrap();
    instead.retain(|_, (wake, _)| wake.strong_count() > 0);
    instead.insert(Arc::as_ptr(wake) as usize, (Arc::downgrade(wake), factory));
}
/// The keyboard and mouse for a connection.
pub fn factory(wake: &WakeSlot) -> Arc<dyn Factory> {
    let instead = INSTEAD.lock().unwrap().get(&(Arc::as_ptr(wake) as usize)).map(|(_, factory)| factory.clone());
    instead.unwrap_or_else(|| Arc::new(NativeFactory))
}
pub struct NativeFactory;
impl Factory for NativeFactory {
    fn open(&self, pid: u32, wake: WakeSlot) -> Result<Arc<dyn Session>> {
        #[cfg(windows)]
        {
            windows::open(pid, wake, true)
        }
        #[cfg(not(windows))]
        {
            let _ = (pid, wake);
            anyhow::bail!("Native input requires Windows")
        }
    }
    #[cfg(windows)]
    fn open_keyboard(&self, pid: u32, wake: WakeSlot) -> Result<Arc<dyn Session>> {
        windows::open(pid, wake, false)
    }
}
impl Binding {
    pub fn from_source_name(hotkey: &str) -> Result<Self> {
        let mut prefix = String::new();
        let mut modifiers = 0;
        let mut at = 0;
        for c in hotkey.chars() {
            let flag = match c {
                '+' => SHIFT,
                '^' => CTRL,
                '!' => ALT,
                _ => break,
            };
            modifiers |= flag;
            prefix.push(c);
            at += c.len_utf8();
        }
        let name = hotkey[at..].to_owned();
        Ok(Self {
            key: parse_key(&name)?,
            name,
            modifiers,
            prefix,
        })
    }
    pub fn parse(hotkey: &str) -> Result<Self> {
        let lower = hotkey.to_lowercase();
        let mut parts = lower.split('+').rev();
        let raw = parts.next().unwrap_or("");
        let name = match raw {
            "left-click" => "LButton",
            "right-click" => "RButton",
            "middle-click" => "MButton",
            _ => raw,
        }
        .to_owned();
        let (mut modifiers, mut prefix) = (0, String::new());
        for modifier in parts.map(str::trim) {
            match modifier {
                "shift" => {
                    modifiers |= SHIFT;
                    prefix.push('+');
                }
                "ctrl" => {
                    modifiers |= CTRL;
                    prefix.push('^');
                }
                "alt" => {
                    modifiers |= ALT;
                    prefix.push('!');
                }
                _ => {}
            }
        }
        let key = parse_key(&name)?;
        Ok(Self {
            key,
            name,
            modifiers,
            prefix,
        })
    }
    pub fn source_name(&self) -> String {
        format!("{}{}", self.prefix, self.name)
    }
    pub fn matches(&self, event: &Event) -> bool {
        self.key.code == event.code && self.modifiers == event.modifiers
    }
}
pub fn parse_key(name: &str) -> Result<Key> {
    let name = name.to_lowercase();
    let mut scan = 0;
    let code = match name.as_str() {
        "lbutton" => 1,
        "rbutton" => 2,
        "mbutton" => 4,
        "xbutton1" => 5,
        "xbutton2" => 6,
        "wheelup" => 256,
        "wheeldown" => 257,
        "wheelleft" => 258,
        "wheelright" => 259,
        "backspace" | "bs" => 8,
        "tab" => 9,
        "enter" | "return" => 13,
        "shift" => 16,
        "ctrl" | "control" => 17,
        "alt" => 18,
        "pause" | "break" => 19,
        "capslock" => 20,
        "esc" | "escape" => 27,
        "space" => 32,
        "pgup" | "prior" => 33,
        "pgdn" | "next" => 34,
        "end" => 35,
        "home" => 36,
        "left" => 37,
        "up" => 38,
        "right" => 39,
        "down" => 40,
        "printscreen" => 44,
        "ins" | "insert" => 45,
        "del" | "delete" => 46,
        "lwin" => 91,
        "rwin" => 92,
        "appskey" => 93,
        "numpadmult" => 106,
        "numpadadd" => 107,
        "numpadsub" => 109,
        "numpaddot" | "numpaddel" => 110,
        "numpaddiv" => 111,
        "numlock" => 144,
        "scrolllock" => 145,
        "lshift" => 160,
        "rshift" => 161,
        "lctrl" | "lcontrol" => 162,
        "rctrl" | "rcontrol" => 163,
        "lalt" => 164,
        "ralt" => 165,
        "volume_mute" => 173,
        "volume_down" => 174,
        "volume_up" => 175,
        "media_next" => 176,
        "media_prev" => 177,
        "media_stop" => 178,
        "media_play_pause" => 179,
        _ => {
            if let Some(number) = name
                .strip_prefix('f')
                .and_then(|n| n.parse::<u16>().ok())
                .filter(|n| (1..=24).contains(n))
            {
                111 + number
            } else if let Some(number) = name
                .strip_prefix("numpad")
                .and_then(|n| n.parse::<u16>().ok())
                .filter(|n| *n <= 9)
            {
                96 + number
            } else if let Some(number) = name
                .strip_prefix("vk")
                .and_then(|n| u16::from_str_radix(n, 16).ok())
                .filter(|n| *n <= 255)
            {
                number
            } else if let Some(number) = name
                .strip_prefix("sc")
                .and_then(|n| u16::from_str_radix(n, 16).ok())
                .filter(|n| *n <= 511)
            {
                scan = number;
                #[cfg(windows)]
                {
                    unsafe {
                        windows_sys::Win32::UI::Input::KeyboardAndMouse::MapVirtualKeyW(
                            u32::from(number & 255) | if number >= 256 { 0xe000 } else { 0 },
                            3,
                        ) as u16
                    }
                }
                #[cfg(not(windows))]
                {
                    anyhow::bail!("Scan-code input requires Windows")
                }
            } else if name.len() == 1 && name.as_bytes()[0].is_ascii_alphanumeric() {
                u16::from(name.as_bytes()[0].to_ascii_uppercase())
            } else {
                let code = match name.as_str() {
                    ";" => 186,
                    "=" => 187,
                    "," => 188,
                    "-" => 189,
                    "." => 190,
                    "/" => 191,
                    "`" => 192,
                    "[" => 219,
                    "\\" => 220,
                    "]" => 221,
                    "'" => 222,
                    _ => 0,
                };
                ensure!(code != 0, "Unsupported native key {name:?}");
                code
            }
        }
    };
    ensure!(code != 0, "Invalid native key {name:?}");
    Ok(Key {
        code,
        scan,
        extended: scan >= 256 || matches!(code,33..=40|44..=46|91..=93|111|144|163|165),
    })
}
pub fn chord(binding: &Binding, gesture: Gesture, physical_modifiers: u8) -> Vec<Stroke> {
    let states: &[bool] = match gesture {
        Gesture::Tap => &[true, false],
        Gesture::Down => &[true],
        Gesture::Up => &[false],
    };
    wrapped(binding, states, physical_modifiers)
}
/// Bring the key into these states one after the other, inside the modifiers that are missing.
fn wrapped(binding: &Binding, states: &[bool], physical_modifiers: u8) -> Vec<Stroke> {
    let mut strokes = vec![];
    let missing = binding.modifiers & !physical_modifiers;
    for (flag, code) in [(SHIFT, 16), (CTRL, 17), (ALT, 18)] {
        if missing & flag != 0 {
            strokes.push(Stroke {
                key: Key {
                    code,
                    scan: 0,
                    extended: false,
                },
                down: true,
            });
        }
    }
    strokes.extend(states.iter().map(|&down| Stroke {
        key: binding.key.clone(),
        down,
    }));
    for (flag, code) in [(ALT, 18), (CTRL, 17), (SHIFT, 16)] {
        if missing & flag != 0 {
            strokes.push(Stroke {
                key: Key {
                    code,
                    scan: 0,
                    extended: false,
                },
                down: false,
            });
        }
    }
    strokes
}
