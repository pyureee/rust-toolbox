use super::*;
use gpui::{Modifiers, MouseButton, NavigationDirection};
use toolbox_native::input::Binding;

pub(super) fn is_binding(key: &str) -> bool {
    key == "macro.toggle" || key.starts_with("macro.key.") || block_settings::is_entry_key(key)
}

/// The focus of the box in the dialog that shows the key of an action.
pub(super) const ACTION_KEY: &str = "macro.action.key";

enum Target {
    Field(String),
    Action(Entity<TextField>),
}

pub(super) struct Recording {
    target: Target,
    pending: Option<String>,
    unsupported: bool,
}

fn binding(key: &str, mods: Modifiers) -> Option<String> {
    // The native parser silently ignores unknown modifier prefixes.
    if mods.platform || mods.function || key.contains('+') || key.trim().is_empty() {
        return None;
    }
    let key = match key {
        "pageup" => "pgup",
        "pagedown" => "pgdn",
        "menu" => "appskey",
        "shift" | "control" | "ctrl" | "alt" => return None,
        other => other,
    };
    let mut value = String::new();
    if mods.control {
        value.push_str("ctrl+");
    }
    if mods.alt {
        value.push_str("alt+");
    }
    if mods.shift {
        value.push_str("shift+");
    }
    value.push_str(key);
    Binding::parse(&value).ok()?;
    Some(value)
}

fn mouse_name(button: MouseButton) -> &'static str {
    match button {
        MouseButton::Left => "left-click",
        MouseButton::Right => "right-click",
        MouseButton::Middle => "middle-click",
        MouseButton::Navigate(NavigationDirection::Back) => "xbutton1",
        MouseButton::Navigate(NavigationDirection::Forward) => "xbutton2",
    }
}

// GPUI delivers printable characters, including shifted punctuation, and
// reports numpad digits as ordinary digits. Resolve only this focused event.
fn keyboard(key: &str, mut mods: Modifiers) -> Option<String> {
    #[cfg(windows)]
    if key.chars().count() == 1 {
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, VkKeyScanW};
        let down = |vk: i32| unsafe { GetKeyState(vk) < 0 };
        let pad = match key {
            "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" => Some((
                96 + i32::from(key.as_bytes()[0] - b'0'),
                format!("numpad{key}"),
            )),
            "*" => Some((106, "numpadmult".into())),
            "+" => Some((107, "numpadadd".into())),
            "-" => Some((109, "numpadsub".into())),
            "." | "," => Some((110, "numpaddot".into())),
            "/" => Some((111, "numpaddiv".into())),
            _ => None,
        };
        if let Some((_, name)) = pad.filter(|(vk, _)| down(*vk)) {
            return binding(&name, mods);
        }
        let ch = u16::try_from(key.chars().next()? as u32).ok()?;
        let scan = unsafe { VkKeyScanW(ch) };
        if scan != -1 {
            let vk = i32::from(scan & 255);
            if down(vk) {
                mods.shift |= down(16);
                if (48..=57).contains(&vk) || (65..=90).contains(&vk) {
                    return binding(&(vk as u8 as char).to_ascii_lowercase().to_string(), mods);
                }
                if matches!(vk, 186..=192 | 219..=223 | 226) {
                    // Match the native parser's punctuation names by virtual key.
                    let symbol = match vk {
                        186 => ";",
                        187 => "=",
                        188 => ",",
                        189 => "-",
                        190 => ".",
                        191 => "/",
                        192 => "\u{60}",
                        219 => "[",
                        220 => "\\",
                        221 => "]",
                        222 => "'",
                        _ => return binding(&format!("vk{vk:02x}"), mods),
                    };
                    return binding(symbol, mods);
                }
            }
        }
    }
    binding(key, mods)
}

/// A pressed key by its name in settings, such as `ctrl+numpad1`.
pub(crate) fn pressed_key(key: &str, mods: Modifiers) -> Option<String> {
    keyboard(key, mods)
}

impl SettingsWindow {
    pub(super) fn recording_field(&self) -> Option<&str> {
        match &self.recording.as_ref()?.target {
            Target::Field(key) => Some(key),
            Target::Action(_) => None,
        }
    }

    /// What the keyboard goes back to after recording.
    fn recorded_from(&self) -> Option<String> {
        Some(match &self.recording.as_ref()?.target {
            Target::Field(key) => key.clone(),
            Target::Action(_) => ACTION_KEY.into(),
        })
    }

    pub(super) fn recording_action(&self) -> bool {
        matches!(
            self.recording.as_ref().map(|r| &r.target),
            Some(Target::Action(_))
        )
    }

    fn start_recording(&mut self, target: Target, window: &mut Window, cx: &mut Context<Self>) {
        self.recording = Some(Recording {
            target,
            pending: None,
            unsupported: false,
        });
        self.saved = None;
        self.error = None;
        self.recording_focus.focus(window, cx);
        cx.notify();
    }

    pub(super) fn record_field(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.start_recording(Target::Field(key.into()), window, cx);
    }

    pub(super) fn record_action(
        &mut self,
        input: Entity<TextField>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.start_recording(Target::Action(input), window, cx);
    }

    pub(super) fn cancel_recording(&mut self, cx: &mut Context<Self>) {
        if self.recording.take().is_some() {
            cx.notify();
        }
    }

    fn accept_key(&mut self, value: Option<String>, cx: &mut Context<Self>) {
        if let Some(recording) = &mut self.recording {
            recording.unsupported = value.is_none();
            recording.pending = value;
            self.error = None;
            cx.notify();
        }
    }

    fn confirm_recording(&mut self, cx: &mut Context<Self>) {
        let Some(recording) = self.recording.take() else {
            return;
        };
        let Some(value) = recording.pending.as_ref() else {
            self.recording = Some(recording);
            return;
        };
        match &recording.target {
            Target::Field(key) => {
                if !self.persist(key, Value::String(value.clone()), cx) {
                    self.recording = Some(recording);
                    return;
                }
                self.restore_focus = Some(key.clone());
            }
            Target::Action(input) => {
                // Only update the draft. Save Macro validates and writes the whole action.
                input.update(cx, |field, cx| field.set_text(value.clone(), cx));
                self.restore_focus = Some(ACTION_KEY.into());
            }
        }
        cx.notify();
    }

    pub(super) fn recording_hint(&self) -> impl IntoElement {
        let unsupported = self.recording.as_ref().is_some_and(|r| r.unsupported);
        div()
            .text_xs()
            .text_color(rgb(if unsupported {
                self.colors.error()
            } else {
                self.colors.muted
            }))
            .child(if unsupported {
                "Unsupported key. Try another or press Esc."
            } else if self.recording_action() {
                "Enter to confirm · Esc to cancel · Then Save Macro"
            } else {
                "Enter to save · Esc to cancel"
            })
    }

    pub(super) fn recording_control(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let label = self
            .recording
            .as_ref()
            .and_then(|r| r.pending.as_ref())
            .map(|s| preview("macro.toggle", &Value::String(s.clone())))
            .unwrap_or_else(|| "Press a key…".to_owned());
        div()
            .id("macro-key-capture")
            .track_focus(&self.recording_focus)
            .min_w(px(94.))
            .min_h(px(26.))
            .px_2()
            .rounded(px(6.))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .text_xs()
            .text_color(rgb(self.colors.accent))
            .bg(tint(self.colors.accent, 0x18))
            .border_1()
            .border_color(rgb(self.colors.accent))
            .when(self.colors.slate, |d| {
                d.h(px(33.))
                    .px(px(10.))
                    .flex_shrink_0()
                    .rounded(px(9.))
                    .bg(rgb(crate::slate::key()))
                    .font_family(crate::slate::MONO)
                    .text_size(px(14.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .whitespace_nowrap()
            })
            .child(label)
            .on_key_down(cx.listener(|view, event: &KeyDownEvent, window, cx| {
                cx.stop_propagation();
                window.prevent_default();
                if event.is_held {
                    return;
                }
                let key = &event.keystroke;
                match key.key.as_str() {
                    "escape" => {
                        view.restore_focus = view.recorded_from();
                        view.cancel_recording(cx);
                    }
                    "enter" => view.confirm_recording(cx),
                    _ => view.accept_key(keyboard(&key.key, key.modifiers), cx),
                }
            }))
            .on_any_mouse_down(
                cx.listener(|view, event: &gpui::MouseDownEvent, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                    view.accept_key(binding(mouse_name(event.button), event.modifiers), cx);
                }),
            )
            .on_scroll(cx.listener(|view, event: &gpui::ScrollEvent, window, cx| {
                let delta = event.delta.pixel_delta(px(16.));
                let key = if delta.y > px(0.) {
                    "wheelup"
                } else if delta.y < px(0.) {
                    "wheeldown"
                } else if delta.x == px(0.) {
                    return;
                } else if event.modifiers.shift {
                    if delta.x > px(0.) {
                        "wheelup"
                    } else {
                        "wheeldown"
                    }
                } else if delta.x > px(0.) {
                    "wheelleft"
                } else {
                    "wheelright"
                };
                window.prevent_default();
                cx.stop_propagation();
                view.accept_key(binding(key, event.modifiers), cx);
            }))
            .on_mouse_down_out(cx.listener(|view, _, _, cx| view.cancel_recording(cx)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recorded_names_match_macro_maker_codes() {
        let mods = Modifiers {
            control: true,
            shift: true,
            ..Default::default()
        };
        for (key, vk) in [
            ("f2", 113),
            ("q", 81),
            ("pageup", 33),
            ("pagedown", 34),
            ("space", 32),
            ("numpad5", 101),
            ("numpadadd", 107),
            ("wheelup", 256),
            ("left-click", 1),
            ("right-click", 2),
            ("middle-click", 4),
            (
                mouse_name(MouseButton::Navigate(NavigationDirection::Back)),
                5,
            ),
            (
                mouse_name(MouseButton::Navigate(NavigationDirection::Forward)),
                6,
            ),
        ] {
            let saved = binding(key, mods).unwrap();
            let parsed = Binding::parse(&saved).unwrap();
            assert_eq!(parsed.key.code, vk);
            assert_eq!(
                parsed.modifiers,
                toolbox_native::input::CTRL | toolbox_native::input::SHIFT
            );
        }
        assert!(binding(
            "q",
            Modifiers {
                platform: true,
                ..mods
            }
        )
        .is_none());
        assert!(binding("unsupported", mods).is_none());
        assert!(binding("+", mods).is_none());
    }
}
