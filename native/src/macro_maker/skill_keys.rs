//! Session-local timing for bound gameplay keys. The existing Macro Maker
//! event stream is the only input. No text translation, injection or disk I/O.
use super::definition::Definition;
use crate::input::Event;
use serde_json::{json, Value};
use std::collections::HashMap;

pub(crate) const EVENT: &str = "game.skill_key";

#[derive(Default)]
pub(crate) struct Trace {
    chat: bool,
    held: HashMap<u16, String>,
}

impl Trace {
    pub(crate) fn observe(
        &mut self,
        definition: Option<&Definition>,
        e: &Event,
        at: Option<u64>,
        active: bool,
    ) -> Option<Value> {
        // Process chat transitions in queue order, including when both Enters
        // were delivered in a single poll. Never publish editing controls.
        if e.focused && e.down && !e.repeat {
            match e.code {
                13 if e.modifiers == 0 => self.chat = !self.chat,
                27 => self.chat = false,
                191 if e.modifiers == 0 => self.chat = true,
                _ => {}
            }
        }
        if !active || !e.focused || self.chat {
            self.held.clear();
            return None;
        }
        if !(9..=254).contains(&e.code) || matches!(e.code, 13 | 27 | 191) {
            return None;
        }
        let def = definition?;
        let (name, phase) = if !e.down {
            (self.held.remove(&e.code)?, "up")
        } else if e.repeat {
            (self.held.get(&e.code)?.clone(), "repeat")
        } else {
            let (name, _) = def
                .bindings
                .iter()
                .find(|(name, b)| def.skill_keys.contains_key(name.as_str()) && b.matches(e))?;
            self.held.insert(e.code, name.clone());
            (name.clone(), "down")
        };
        let bases = def.skill_keys.get(&name)?;
        Some(json!({"at":at,"key":name,"phase":phase,"skills":bases}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::CTRL;
    fn key(code: u16, down: bool) -> Event {
        Event {
            code,
            down,
            modifiers: 0,
            focused: true,
            repeat: false,
        }
    }
    #[test]
    fn only_mapped_focused_gameplay_keys_have_timing() {
        let d = Definition::compile(json!({"enabled":true,
            "skills":{"21":{"enabled":true,"key":"r"},"15":{"enabled":true,"key":"F2"},
                "22":{"enabled":true,"key":"F2"},"3":{"enabled":true,"key":"ctrl+e"},
                "4":{"enabled":false,"key":"c"},"1":{"enabled":true,"key":"lbutton"}},
            "hotkeys":{"q":{"enabled":true}}
        }))
        .unwrap();
        let mut trace = Trace::default();
        let mut send = |e: Event, active| trace.observe(Some(&d), &e, Some(12345), active);
        let r = key(82, true);
        assert!(send(r.clone(), false).is_none());
        for code in [1, 67, 81, 65, 69] {
            assert!(send(key(code, true), true).is_none());
        }
        assert!(send(
            Event {
                focused: false,
                ..r.clone()
            },
            true
        )
        .is_none());
        let down = send(r.clone(), true).unwrap();
        assert_eq!(
            down,
            json!({"key":"r","at":12345,"phase":"down","skills":[21]})
        );
        assert_eq!(
            send(
                Event {
                    repeat: true,
                    ..r.clone()
                },
                true
            )
            .unwrap()["phase"],
            "repeat"
        );
        assert_eq!(send(key(82, false), true).unwrap()["phase"], "up");
        assert_eq!(
            send(key(113, true), true).unwrap()["skills"],
            json!([15, 22])
        );
        assert_eq!(
            send(
                Event {
                    modifiers: CTRL,
                    ..key(69, true)
                },
                true
            )
            .unwrap()["key"],
            "^e"
        );
        assert_eq!(send(key(69, false), true).unwrap()["key"], "^e");
        for open in [13, 191] {
            assert!(send(key(open, true), true).is_none());
            assert!(send(r.clone(), true).is_none());
            assert!(send(key(82, false), true).is_none());
            assert!(send(key(27, true), true).is_none());
            assert!(send(r.clone(), true).is_some());
        }
        assert!(send(key(82, false), false).is_none());
        assert!(send(key(82, false), true).is_none());
    }
}
