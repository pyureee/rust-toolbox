use crate::text_field::{TextEvent, TextField};
use gpui::{
    div, prelude::*, px, relative, rgb, rgba, App, Context, Entity, FocusHandle, FontWeight,
    KeyDownEvent, SharedString, Window,
};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
};
use toolbox_native::frontend::{block_settings, Controller};

mod auto_block;
mod auto_pot;

#[derive(Clone, Copy, PartialEq)]
struct Colors {
    ink: u32,
    muted: u32,
    accent: u32,
}
impl Colors {
    fn edge(self) -> gpui::Hsla {
        tint(self.ink, 0x32)
    }
    fn line(self) -> gpui::Hsla {
        tint(self.ink, 0x20)
    }
    fn error(self) -> u32 {
        if self.ink > 0x808080 {
            0xffac9c
        } else {
            0x8b3027
        }
    }
}
fn tint(color: u32, alpha: u32) -> gpui::Hsla {
    rgba(color << 8 | alpha).into()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Section {
    Switches,
    Plugins,
    Values,
    Collections,
    Diagnostics,
}
impl Section {
    const ALL: [Self; 4] = [
        Self::Switches,
        Self::Values,
        Self::Collections,
        Self::Diagnostics,
    ];
    const PR: [Self; 4] = [Self::Switches, Self::Plugins, Self::Values, Self::Diagnostics];
    fn title(self, is_pr: bool) -> &'static str {
        match self {
            Self::Switches if is_pr => "PR Settings",
            Self::Plugins => "Plugins",
            Self::Values if is_pr => "PR Values",
            Self::Switches => "Options",
            Self::Values => "Values",
            Self::Collections => "Lists & rules",
            Self::Diagnostics => "Diagnostics",
        }
    }
    fn for_field(key: &str, value: &Value) -> Self {
        let normalized = key.to_ascii_lowercase();
        if normalized.starts_with("debug")
            || matches!(
                normalized.as_str(),
                "logging" | "loglevel" | "log_level" | "verbose" | "diagnostics"
            )
        {
            Self::Diagnostics
        } else if value.is_boolean() {
            Self::Switches
        } else if value.is_array() || value.is_object() {
            Self::Collections
        } else {
            Self::Values
        }
    }
}

// Preserve common acronyms and split snake_case, camelCase and acronym boundaries.
fn field_label(module: &str, key: &str) -> String {
    if module == "auto-pot" {
        if let Some(name) = auto_pot::saved_label(key) {
            return name.into();
        }
    }
    if module == "camera-control" {
        if let Some(name) = camera::saved_label(key) {
            return name.into();
        }
    }
    if module == "macro-maker" {
        match key {
            "macro.enabled" => return "Enable Class Macros".into(),
            "toggleRepeaterKeyEnabled" => return "Use Repeater Toggle Key".into(),
            "macro.toggle" => return "Repeater Toggle Key".into(),
            "repeaterEnabled" => return "Repeater".into(),
            "repeaterStartSuspended" => return "Start Repeater Suspended".into(),
            "repeaterOnlyInCombat" => return "Repeater Only in Combat".into(),
            _ => {}
        }
    }
    if module == "ping-remover-legacy" {
        if let Some((plugin, id)) = block_settings::skill_path(key) {
            return block_settings::label(plugin, id);
        }
        if let Some((_, name)) = PR_SETTINGS.iter().chain(PR_PLUGINS).find(|(k, _)| *k == key) {
            return (*name).into();
        }
        match key {
            "maxPingCacheSize" => return "Max Ping Cache Size".into(),
            "maxAcceptedJitter" => return "Max Accepted Jitter".into(),
            "pb" => return "Gunner PB Speed (ms)".into(),
            _ => {}
        }
    }
    label(key)
}

const PR_SETTINGS: &[(&str, &str)] = &[
    ("enabled", "Enabled"),
    ("block", "Smooth Block"),
    ("jaunt", "Jaunt"),
    ("printPing", "Print Ping"),
    ("printJitter", "Print Jitter"),
    ("fakePing", "Fake Ping"),
    ("bpr", "Boss Ping Remover"),
    ("predictAttack", "Predict Attack"),
];
const PR_PLUGINS: &[(&str, &str)] = &[
    ("easy_ohs", "Easy OHS"),
    ("lancer_auto_block.enabled", "Lancer Auto Block"),
    ("zerk_auto_block.enabled", "Zerk Auto Block"),
    ("lancer_entry_precast.enabled", "Lancer Entry Precast (Experimental, might cause issues)"),
];

const REPEATER_MODES: [&str; 2] = ["repeaterOnlyInCombat", "toggleRepeaterKeyEnabled"];

fn mode_locked(data: &Value, key: &str) -> bool {
    if key == "repeaterStartSuspended" {
        return data["repeaterEnabled"] == false
            || data["toggleRepeaterKeyEnabled"] != true;
    }
    data["repeaterEnabled"] == false
        || REPEATER_MODES
            .iter()
            .any(|other| *other != key && data[*other] == true)
}

fn macro_order(key: &str) -> usize {
    [
        "enabled",
        "repeaterEnabled",
        "repeaterOnlyInCombat",
        "toggleRepeaterKeyEnabled",
        "repeaterStartSuspended",
    ]
    .iter()
    .position(|k| *k == key)
    .unwrap_or(usize::MAX)
}

fn label(key: &str) -> String {
    let chars: Vec<_> = key.chars().collect();
    let mut words: Vec<String> = Vec::new();
    let mut word = String::new();
    for (i, &c) in chars.iter().enumerate() {
        let previous = i.checked_sub(1).map(|j| chars[j]);
        let next = chars.get(i + 1);
        let split = !c.is_alphanumeric()
            || (c.is_uppercase()
                && previous.is_some_and(|p| {
                    p.is_lowercase()
                        || p.is_ascii_digit()
                        || (p.is_uppercase() && next.is_some_and(|n| n.is_lowercase()))
                }));
        if split && !word.is_empty() {
            words.push(std::mem::take(&mut word));
        }
        if c.is_alphanumeric() {
            word.push(c);
        }
    }
    if !word.is_empty() {
        words.push(word);
    }
    let mut out = Vec::new();
    for (i, part) in words.iter().enumerate() {
        let lower = part.to_lowercase();
        let formatted = match lower.as_str() {
            "id" | "ui" | "npc" | "dps" | "hp" | "mp" | "json" | "url" | "rgb" | "fps" | "http"
            | "api" | "css" => lower.to_uppercase(),
            "ids" => "IDs".to_string(),
            "ms" => "ms".to_string(),
            _ if i == 0 => {
                let mut c = lower.chars();
                c.next()
                    .map(|first| first.to_uppercase().collect::<String>() + c.as_str())
                    .unwrap_or_default()
            }
            _ => lower,
        };
        out.push(formatted);
    }
    let result = out.join(" ");
    if result.is_empty() {
        key.to_owned()
    } else {
        result
    }
}
fn format_editor(value: &Value) -> String {
    value
        .as_str()
        .map(str::to_owned)
        .unwrap_or_else(|| value.to_string())
}
fn count_label(count: usize, singular: &str, plural: &str) -> String {
    format!("{count} {}", if count == 1 { singular } else { plural })
}
fn preview(key: &str, value: &Value) -> String {
    match value {
        Value::Array(list) => count_label(list.len(), "item", "items"),
        Value::Object(object) => count_label(object.len(), "entry", "entries"),
        Value::Null => "Not set".into(),
        Value::String(s)
            if s.is_empty()
                && (key.starts_with("macro.key.") || block_settings::is_entry_key(key)) =>
        {
            "Key".into()
        }
        // Entry keys keep the original ^q style. Show them like every other key.
        Value::String(s) if block_settings::is_entry_key(key) => {
            let name = s.trim_start_matches(['^', '!', '+']);
            let mut shown = String::new();
            for (mark, modifier) in [('^', "ctrl+"), ('!', "alt+"), ('+', "shift+")] {
                if s[..s.len() - name.len()].contains(mark) {
                    shown.push_str(modifier);
                }
            }
            shown.push_str(name);
            preview("macro.toggle", &Value::String(shown))
        }
        Value::String(s) if key.starts_with("macro.key.") || key == "macro.toggle" => s
            .split('+')
            .map(|part| match part.to_ascii_lowercase().as_str() {
                "lbutton" | "left-click" => "LMB".into(),
                "rbutton" | "right-click" => "RMB".into(),
                "mbutton" | "middle-click" => "MMB".into(),
                "xbutton1" => "Mouse 4".into(),
                "xbutton2" => "Mouse 5".into(),
                "wheelup" => "Wheel Up".into(),
                "wheeldown" => "Wheel Down".into(),
                "wheelleft" => "Wheel Left".into(),
                "wheelright" => "Wheel Right".into(),
                "down" => "Down".into(),
                "up" => "Up".into(),
                "left" => "Left".into(),
                "right" => "Right".into(),
                "tab" => "Tab".into(),
                "ctrl" => "Ctrl".into(),
                "shift" => "Shift".into(),
                "alt" => "Alt".into(),
                _ => part.to_ascii_uppercase(),
            })
            .collect::<Vec<String>>()
            .join("+"),
        Value::String(s) if s.is_empty() => "Empty".into(),
        Value::String(_)
            if {
                let k = key.to_ascii_lowercase();
                k.contains("password")
                    || k.contains("secret")
                    || k.contains("token")
                    || k.contains("apikey")
                    || k.contains("api_key")
                    || k.contains("webhook")
            } =>
        {
            "Hidden value".into()
        }
        _ => format_editor(value),
    }
}
fn parse_value(previous: &Value, raw: &str) -> Result<Value, String> {
    if previous.is_string() {
        return Ok(Value::String(raw.into()));
    }
    let expected = match previous {
        Value::Number(_) => "a number",
        Value::Array(_) => "a JSON list, such as [1, 2]",
        Value::Object(_) => "a JSON object, such as {\"name\": 1}",
        Value::Bool(_) => "true or false",
        _ => "null",
    };
    let parsed: Value = serde_json::from_str(raw).map_err(|_| format!("Enter {expected}."))?;
    if std::mem::discriminant(previous) != std::mem::discriminant(&parsed) {
        return Err(format!("This setting expects {expected}."));
    }
    Ok(parsed)
}

pub struct SettingsWindow {
    id: String,
    name: String,
    controller: Arc<Mutex<Controller>>,
    data: Value,
    classes: Vec<String>,
    selected_class: Option<String>,
    class_fields: Value,
    action_editor: Option<actions::Editor>,
    picker_open: bool,
    block_panel: Option<&'static str>,
    picker_bounds: gpui::Bounds<gpui::Pixels>,
    scrollbar_bounds: gpui::Bounds<gpui::Pixels>,
    scroll: gpui::ScrollHandle,
    thumb_grab: Option<gpui::Pixels>,
    input: Entity<TextField>,
    editing: Option<String>,
    recording: Option<key_capture::Recording>,
    recording_focus: FocusHandle,
    // Failed switches stay on their saved value; Close will retry instead of pretending it saved.
    retry: Option<(String, Value)>,
    error: Option<(String, String)>,
    saved: Option<String>,
    ninja_apply_color: String,
    color_picker_open: bool,
    boss_cards_collections: Vec<toolbox_native::auto_boss_cards::CollectionOption>,
    boss_cards_menu: Option<boss_cards::BossCardsSlot>,
    potions: Value,
    potions_error: Option<String>,
    boss_cards_bounds: [gpui::Bounds<gpui::Pixels>; 2],
    colors: Colors,
    focus: BTreeMap<String, FocusHandle>,
    discard_focus: FocusHandle,
    restore_focus: Option<String>,
    blur_registered: bool,
}
impl SettingsWindow {
    pub fn embedded(
        id: String,
        name: String,
        controller: Arc<Mutex<Controller>>,
        cx: &mut App,
    ) -> anyhow::Result<Entity<Self>> {
        let data = controller
            .lock()
            .map_err(|_| anyhow::anyhow!("Toolbox settings are unavailable"))?
            .read_settings(&id)?;
        anyhow::ensure!(
            data.is_object(),
            "This mod does not have an editable settings object"
        );
        let classes = if id == "macro-maker" {
            controller.lock().unwrap().macro_classes()
        } else {
            Vec::new()
        };
        let boss_cards_collections = if id == "auto-boss-cards" {
            controller.lock().unwrap().read_boss_cards_collections()
        } else {
            Vec::new()
        };
        Ok(cx.new(move |cx: &mut Context<Self>| {
            let input = cx.new(|cx| TextField::new("Enter a value", cx));
            cx.subscribe(&input, |view, _, event, cx| {
                match event {
                    TextEvent::Changed(text) => {
                        if let Some(key) = &view.editing {
                            // Ignore deferred notifications from a previously active field.
                            if view.error.is_some() && view.input.read(cx).text == *text {
                                if ninja::is_ninja_key(key) {
                                    view.error = ninja::validate_edit(key, text)
                                        .err()
                                        .map(|error| (key.clone(), error));
                                } else if auto_pot::is_box(&view.id, key) {
                                    view.error = auto_pot::validate(key, text)
                                        .err()
                                        .filter(|_| !text.trim().is_empty())
                                        .map(|error| (key.clone(), error));
                                } else if camera::is_dial(&view.id, key) {
                                    view.error = camera::validate(key, text)
                                        .err()
                                        .filter(|_| !text.trim().is_empty())
                                        .map(|error| (key.clone(), error));
                                } else if boss_cards::is_mresist_key(key) {
                                    view.error = boss_cards::validate_mresist(text)
                                        .err()
                                        .map(|error| (key.clone(), error));
                                } else {
                                    view.error = view.field(key).and_then(|old| {
                                        let parsed = match parse_value(old, text) {
                                            Ok(v) => v,
                                            Err(error) => return Some((key.clone(), error)),
                                        };
                                        if view.id == "ping-remover-legacy" && key == "pb" {
                                            let n = parsed.as_f64().unwrap_or(f64::NAN);
                                            if !(210.0..=420.0).contains(&n) {
                                                return Some((
                                                    key.clone(),
                                                    "PB speed should be between 210 and 420.".into(),
                                                ));
                                            }
                                        }
                                        None
                                    });
                                }
                                cx.notify();
                            }
                        }
                    }
                    TextEvent::Cancel => {
                        view.restore_focus = view.editing.clone();
                        view.discard(cx);
                    }
                    TextEvent::Submit => {
                        let key = view.editing.clone();
                        if view.finish_edit(cx) {
                            view.restore_focus = key;
                        }
                    }
                }
            })
            .detach();
            let mut view = Self {
                id,
                name,
                controller,
                data,
                classes,
                selected_class: None,
                class_fields: Value::Null,
                action_editor: None,
                picker_open: false,
                block_panel: None,
                picker_bounds: Default::default(),
                scrollbar_bounds: Default::default(),
                scroll: gpui::ScrollHandle::new(),
                thumb_grab: None,
                input,
                editing: None,
                recording: None,
                recording_focus: cx.focus_handle(),
                retry: None,
                error: None,
                saved: None,
                ninja_apply_color: "#FF4400".into(),
                color_picker_open: false,
                boss_cards_collections,
                boss_cards_menu: None,
                potions: Value::Null,
                potions_error: None,
                boss_cards_bounds: Default::default(),
                colors: Colors {
                    ink: 0xf4f6f9,
                    muted: 0xced5df,
                    accent: 0x80bdf0,
                },
                focus: BTreeMap::new(),
                discard_focus: cx.focus_handle(),
                restore_focus: None,
                blur_registered: false,
            };
            view.load_potions();
            view
        }))
    }

    pub fn set_appearance(&mut self, ink: u32, muted: u32, accent: u32, cx: &mut Context<Self>) {
        let next = Colors { ink, muted, accent };
        if self.colors != next {
            self.colors = next;
            cx.notify();
        }
    }
    fn discard(&mut self, cx: &mut Context<Self>) {
        self.editing = None;
        self.retry = None;
        self.error = None;
        cx.notify();
    }
    fn field(&self, key: &str) -> Option<&Value> {
        if self.id == "ping-remover-legacy" {
            if let Some((plugin, id)) = block_settings::skill_path(key) {
                return Some(block_settings::value(&self.data, plugin, id));
            }
            if let Some(parent) = key.strip_suffix(".enabled") {
                return self.data.get(parent)?.get("enabled").filter(|v| v.is_boolean());
            }
        }
        self.class_fields.get(key).or_else(|| self.data.get(key))
    }

    fn persist(&mut self, key: &str, value: Value, cx: &mut Context<Self>) -> bool {
        if self.field(key) == Some(&value) {
            self.error = None;
            return true;
        }
        let result = self
            .controller
            .lock()
            .map_err(|_| anyhow::anyhow!("Toolbox settings are unavailable"))
            .and_then(|mut c| {
                if let Some(class) = self
                    .selected_class
                    .as_deref()
                    .filter(|_| self.class_fields.get(key).is_some())
                {
                    // Only the On switch can start editing an unbound, inactive row.
                    if let Some(id) = key.strip_prefix("macro.key.") {
                        if self.class_fields[format!("macro.repeat.{id}")] != true {
                            return c.set_macro_field(class, &format!("macro.bind.{id}"), value);
                        }
                    }
                    c.set_macro_field(class, key, value)
                } else {
                    c.set_setting(&self.id, key, value)
                }
            });
        match result {
            Ok(data) => {
                if self.class_fields.get(key).is_some() {
                    self.class_fields = data;
                } else {
                    self.data = data;
                }
                self.error = None;
                self.saved = Some(
                    key.rsplit_once('.')
                        .and_then(|(_, id)| self.class_fields["macro.names"][id].as_str())
                        .map(str::to_owned)
                        .unwrap_or_else(|| field_label(&self.id, key)),
                );
                cx.notify();
                true
            }
            Err(error) => {
                self.error = Some((key.into(), format!("{error:#}")));
                cx.notify();
                false
            }
        }
    }
    /// Flush the active editor even if its Enter/blur event has not been delivered yet.
    /// Re-read the actual input entity and complete the write before allowing the tab to close.
    pub fn finish_edit(&mut self, cx: &mut Context<Self>) -> bool {
        // Only Enter commits a recorded binding, never blur or a page change.
        self.cancel_recording(cx);
        if let Some(key) = self.editing.clone() {
            if ninja::is_ninja_key(&key) {
                let raw = self.input.read(cx).text.clone();
                if !self.ninja_commit_edit(&key, &raw, cx) {
                    return false;
                }
                self.editing = None;
                self.error = None;
                cx.notify();
                return true;
            }
            if auto_pot::is_box(&self.id, &key) {
                let raw = self.input.read(cx).text.clone();
                if !self.pot_commit(&key, &raw, cx) {
                    return false;
                }
                self.editing = None;
                self.error = None;
                cx.notify();
                return true;
            }
            if camera::is_dial(&self.id, &key) {
                let raw = self.input.read(cx).text.clone();
                if !self.camera_commit(&key, &raw, cx) {
                    return false;
                }
                self.editing = None;
                self.error = None;
                cx.notify();
                return true;
            }
            if boss_cards::is_mresist_key(&key) {
                let raw = self.input.read(cx).text.clone();
                if !self.boss_cards_commit_mresist(&raw, cx) {
                    return false;
                }
                self.editing = None;
                self.error = None;
                cx.notify();
                return true;
            }
            let Some(old) = self.field(&key) else {
                self.error = Some((key, "This setting is no longer available.".into()));
                cx.notify();
                return false;
            };
            match parse_value(old, &self.input.read(cx).text) {
                Ok(value) => {
                    if self.id == "ping-remover-legacy" && key == "pb" {
                        let n = value.as_f64().unwrap_or(f64::NAN);
                        if !(210.0..=420.0).contains(&n) {
                            self.error =
                                Some((key, "PB speed should be between 210 and 420.".into()));
                            cx.notify();
                            return false;
                        }
                    }
                    if !self.persist(&key, value, cx) {
                        return false;
                    }
                }
                Err(message) => {
                    self.error = Some((key, message));
                    cx.notify();
                    return false;
                }
            }
            self.editing = None;
            self.error = None;
            cx.notify();
        }
        if let Some((key, value)) = self.retry.clone() {
            if !self.persist(&key, value, cx) {
                return false;
            }
            self.retry = None;
            cx.notify();
        }
        true
    }
    fn activate(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        let retrying_this_switch = self.retry.as_ref().is_some_and(|(id, _)| id == key);
        if !self.finish_edit(cx) {
            if self.editing.is_some() {
                self.input.read(cx).focus.clone().focus(window, cx);
            }
            return;
        }
        // An explicit retry that succeeded already performed the user's toggle.
        if retrying_this_switch {
            return;
        }
        // A held-key repeater cannot run until its physical key is known.
        let binding = key
            .strip_prefix("macro.repeat.")
            .map(|id| format!("macro.key.{id}"));
        let key = binding
            .as_deref()
            .filter(|field| self.class_fields[*field] == "" && self.class_fields[key] != true)
            .unwrap_or(key);
        let Some(value) = self.field(key).cloned() else {
            return;
        };
        if key_capture::is_binding(key) {
            self.record_field(key, window, cx);
            return;
        }
        if let Some(handle) = self.focus.get(key) {
            handle.focus(window, cx);
        }
        if let Some(on) = value.as_bool() {
            let next = Value::Bool(!on);
            if !self.persist(key, next.clone(), cx) {
                self.retry = Some((key.into(), next));
            }
        } else if !value.is_null() {
            self.editing = Some(key.into());
            self.input
                .update(cx, |input, cx| input.set_text(format_editor(&value), cx));
            self.input.read(cx).focus.clone().focus(window, cx);
            cx.notify();
        }
    }
    /// Refresh displayed values from the live store while the user is not editing
    /// or retrying a field, so in-game command changes reflect immediately.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        if self.editing.is_some() || self.retry.is_some() {
            return;
        }
        let Ok(data) = self
            .controller
            .lock()
            .map_err(|_| anyhow::anyhow!("Toolbox settings are unavailable"))
            .and_then(|c| c.read_settings(&self.id))
        else {
            return;
        };
        if data.is_object() && data != self.data {
            self.data = data;
            cx.notify();
        }
        let before = (self.potions.clone(), self.potions_error.clone());
        self.load_potions();
        if (&self.potions, &self.potions_error) != (&before.0, &before.1) {
            cx.notify();
        }
    }
    fn control(
        &self,
        key: &str,
        value: &Value,
        index: usize,
        locked: bool,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let p = self.colors;
        let skill_key = key.starts_with("macro.key.");
        let compact = self.id == "ping-remover-legacy"
            || skill_key
            || key.starts_with("macro.repeat.")
            || key.starts_with("macro.active.");
        if self.recording_field() == Some(key) {
            return self.recording_control(cx).into_any_element();
        }
        if self.editing.as_deref() == Some(key) {
            let invalid = self.error.as_ref().is_some_and(|(k, _)| k == key);
            return div()
                .w(relative(0.54))
                .when(self.id == "ping-remover-legacy", |e| e.w(px(120.)).flex_shrink_0())
                .when(skill_key, |e| e.w(px(94.)).flex_shrink_0())
                .max_w(px(480.))
                .min_w_0()
                .px_2()
                .py_1()
                .rounded(px(6.))
                .border_1()
                .border_color(rgb(if invalid { p.error() } else { p.accent }))
                .bg(tint(p.ink, 0x06))
                .child(self.input.clone())
                .into_any_element();
        }
        if value.is_null() {
            return div()
                .text_sm()
                .text_color(rgb(p.muted))
                .child("Not set")
                .into_any_element();
        }
        let click = key.to_string();
        let press = click.clone();
        let on = value.as_bool();
        let button = div()
            .id(SharedString::from(format!("value-{key}")))
            .when(!locked, |b| {
                b.track_focus(
                    &self.focus[key]
                        .clone()
                        .tab_index(index as isize)
                        .tab_stop(true),
                )
            })
            .min_w_0()
            .min_h(px(if compact { 32. } else { 38. }))
            .flex()
            .items_center()
            .gap(px(if compact { 6. } else { 12. }))
            .px(px(if compact { 8. } else { 13. }))
            .when(skill_key, |b| {
                b.min_w(px(94.)).flex_shrink_0().justify_center()
            })
            .py(px(5.))
            .rounded(px(9.))
            .border_1()
            .border_color(if on == Some(true) {
                tint(p.accent, 0x8c)
            } else {
                p.edge()
            })
            .bg(if on == Some(true) {
                tint(p.accent, 0x18)
            } else {
                tint(p.ink, 0x05)
            })
            .when(locked && !value.is_boolean(), |b| b.opacity(0.4))
            .when(!locked, |b| {
                b.hover(move |s| {
                    s.bg(tint(p.accent, 0x20))
                        .border_color(tint(p.accent, 0xb3))
                })
                .focus_visible(move |s| s.border_color(rgb(p.accent)))
                .cursor_pointer()
                .on_click(cx.listener(move |view, _, window, cx| view.activate(&click, window, cx)))
                .on_key_down(cx.listener(
                    move |view, event: &KeyDownEvent, window, cx| {
                        if !event.is_held
                            && !event.keystroke.modifiers.control
                            && matches!(event.keystroke.key.as_str(), "space" | "enter")
                        {
                            view.activate(&press, window, cx);
                            cx.stop_propagation();
                        }
                    },
                ))
            });
        if let Some(on) = on {
            button
                .min_w(px(if compact { 78. } else { 92. }))
                .flex_shrink_0()
                .justify_between()
                .child(div().text_sm().child(if key.starts_with("macro.repeat.") {
                    "Repeater"
                } else if key.starts_with("macro.active.") {
                    "Macro"
                } else if on {
                    "On"
                } else {
                    "Off"
                }))
                .child(
                    div()
                        .w(px(35.))
                        .h(px(20.))
                        .px(px(2.))
                        .flex()
                        .items_center()
                        .rounded_full()
                        .when(on, |track| track.justify_end())
                        .bg(tint(
                            if on { p.accent } else { p.muted },
                            if on { 0xa0 } else { 0x58 },
                        ))
                        .child(div().size(px(15.)).rounded_full().bg(rgb(p.ink))),
                )
                .into_any_element()
        } else {
            button
                .max_w(relative(0.54))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_sm()
                        .child(preview(key, value)),
                )
                .when(!skill_key, |button| button.child(
                    div()
                        .flex_shrink_0()
                        .text_xs()
                        .text_color(rgb(p.accent))
                        .child(if key_capture::is_binding(key) { "Set" } else { "Edit" }),
                ))
                .into_any_element()
        }
    }
    fn row(
        &self,
        key: &str,
        value: &Value,
        index: usize,
        locked: bool,
        list_item: Option<usize>,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let p = self.colors;
        let skill = key.strip_prefix("macro.repeat.");
        let binding = skill.map(|id| format!("macro.key.{id}"));
        let matches_row = |field: &str| {
            field == key
                || binding.as_deref() == Some(field)
                || skill.is_some_and(|id| field.strip_prefix("macro.active.") == Some(id))
        };
        let editing = self.editing.as_deref().is_some_and(matches_row);
        let recording = self.recording_field().is_some_and(matches_row);
        let error = self.error.as_ref().filter(|(k, _)| matches_row(k));
        let title = skill
            .map(|id| {
                self.class_fields["macro.names"][id]
                    .as_str()
                    .unwrap_or(id)
                    .to_owned()
            })
            .unwrap_or_else(|| field_label(&self.id, key));
        let controls = if let (Some(id), Some(item), Some(field)) = (skill, list_item, &binding) {
            let assigning = self.recording_field() == Some(field.as_str());
            let enabled = value == true || assigning;
            div()
                .flex()
                .flex_shrink_0()
                .items_center()
                .gap(px(7.))
                .child(self.macro_button(id, item, cx))
                .child(self.control(key, &Value::Bool(enabled), index, locked, cx))
                .child(self.control(field, &self.class_fields[field], index + 1, !enabled, cx))
                .into_any_element()
        } else if let Some(plugin) = self.block_plugin(key) {
            div()
                .flex()
                .items_center()
                .gap(px(7.))
                .flex_shrink_0()
                .child(self.block_button(plugin, index, cx))
                .child(self.control(key, value, index + 1, locked, cx))
                .into_any_element()
        } else {
            self.control(key, value, index, locked, cx)
        };
        let compact = skill.is_some() || self.id == "ping-remover-legacy";
        let mut row = div()
            .flex()
            .flex_col()
            .min_w_0()
            .when(
                compact || (self.id == "macro-maker" && REPEATER_MODES.contains(&key)),
                |row| row.flex_1(),
            )
            .when(locked && value.is_boolean(), |row| row.opacity(0.4))
            .px(px(if compact { 11. } else { 16. }))
            .py(px(if compact { 6. } else { 10. }))
            .gap_1()
            .rounded(px(11.))
            .border_1()
            .border_color(if editing || recording || value.as_bool() == Some(true) {
                tint(p.accent, 0x86)
            } else {
                p.edge()
            })
            .bg(if editing || recording || value.as_bool() == Some(true) {
                tint(p.accent, 0x1c)
            } else {
                tint(p.ink, 0x08)
            })
            .child(
                div()
                    .flex()
                    .w_full()
                    .min_h(px(32.))
                    .items_center()
                    .justify_between()
                    .when(skill.is_some(), |row| row.flex_wrap())
                    .gap(px(if compact { 7. } else { 12. }))
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .when(skill.is_some(), |name| name.min_w(px(110.)))
                            .text_size(px(if compact { 14. } else { 15. }))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(title),
                    )
                    .child(controls),
            );
        if let Some((_, message)) = error {
            let discard = div()
                .id(SharedString::from(format!("discard-{key}")))
                .track_focus(
                    &self
                        .discard_focus
                        .clone()
                        .tab_index(index as isize + if binding.is_some() || self.block_plugin(key).is_some() { 2 } else { 1 })
                        .tab_stop(true),
                )
                .flex_shrink_0()
                .min_h(px(28.))
                .flex()
                .items_center()
                .px_2()
                .text_xs()
                .rounded(px(5.))
                .border_1()
                .border_color(p.edge())
                .cursor_pointer()
                .focus_visible(move |el| el.border_color(rgb(p.accent)))
                .child("Discard edit")
                .on_click(cx.listener(|view, _, _, cx| view.discard(cx)))
                .on_key_down(cx.listener(|view, event: &KeyDownEvent, _, cx| {
                    if !event.is_held
                        && matches!(event.keystroke.key.as_str(), "space" | "enter" | "escape")
                    {
                        view.discard(cx);
                        cx.stop_propagation();
                    }
                }));
            row = row.child(
                div()
                    .flex()
                    .gap_2()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .text_xs()
                            .text_color(rgb(p.error()))
                            .child(format!("Not saved: {message}")),
                    )
                    .child(discard),
            );
        } else if recording {
            row = row.child(self.recording_hint());
        } else if editing {
            let hint = match value {
                Value::Array(_) => "JSON list",
                Value::Object(_) => "JSON object",
                Value::Number(_) => "Number",
                _ => "Text",
            };
            row = row.child(
                div()
                    .text_xs()
                    .text_color(rgb(p.muted))
                    .child(format!("{hint} · Enter to finish, Esc to discard")),
            );
        }
        if let Some(editor) = self
            .action_editor
            .as_ref()
            .filter(|e| Some(e.skill.as_str()) == skill)
        {
            return row
                .id(SharedString::from(format!("macro-card-open-{}", editor.skill)))
                .on_mouse_down_out(cx.listener(|view, event: &gpui::MouseDownEvent, _, cx| {
                    if !view.scrollbar_bounds.contains(&event.position) {
                        view.discard_action(cx);
                    }
                }))
                .child(self.action_panel(editor, index + 2, cx))
                .into_any_element();
        }
        row.into_any_element()
    }
}
mod actions;
mod key_capture;
mod boss_cards;
mod camera;
mod classes;
mod ninja;
mod scrollbar;
impl Render for SettingsWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.blur_registered {
            self.blur_registered = true;
            cx.on_blur(&self.recording_focus.clone(), window, |view, window, cx| {
                if !view.recording_focus.is_focused(window) {
                    view.cancel_recording(cx);
                }
            }).detach();
            cx.on_blur(
                &self.input.read(cx).focus.clone(),
                window,
                |view, window, cx| {
                    if view.editing.is_some() && !view.input.read(cx).focus.is_focused(window) {
                        view.finish_edit(cx);
                    }
                },
            )
            .detach();
        }
        if let Some(object) = self.data.as_object() {
            for key in object.keys().chain(
                self.class_fields
                    .as_object()
                    .into_iter()
                    .flat_map(|map| map.keys()),
            ) {
                self.focus
                    .entry(key.clone())
                    .or_insert_with(|| cx.focus_handle());
            }
            if self.id == "auto-pot" {
                for key in auto_pot::focus_keys(&self.potions) {
                    self.focus.entry(key).or_insert_with(|| cx.focus_handle());
                }
            }
            if self.id == "camera-control" {
                for key in camera::focus_keys() {
                    self.focus.entry(key).or_insert_with(|| cx.focus_handle());
                }
            }
            if self.id == "ping-remover-legacy" {
                if self.block_panel.is_some_and(|plugin| self.data[plugin]["enabled"] != true) {
                    self.block_panel = None;
                }
                if let Some(plugin) = self.block_panel {
                    for key in block_settings::fields(&self.data, plugin) {
                        self.focus.entry(key).or_insert_with(|| cx.focus_handle());
                    }
                }
                for &(key, _) in PR_PLUGINS {
                    if let Some(plugin) = self.block_plugin(key) {
                        self.focus.entry(plugin.into()).or_insert_with(|| cx.focus_handle());
                    }
                    if self.field(key).is_some() {
                        self.focus
                            .entry(key.into())
                            .or_insert_with(|| cx.focus_handle());
                    }
                }
            }
        }
        if let Some(key) = self.restore_focus.take() {
            if let Some(target) = self.focus.get(&key) {
                target.focus(window, cx);
            }
        }
        let p = self.colors;
        let live = Controller::mod_settings_apply_live(&self.id);
        let (running, can_reload) = {
            let c = self.controller.lock().unwrap();
            (c.snapshot().engine.is_some(), c.can_reload_module(&self.id))
        };
        let is_macro = self.id == "macro-maker";
        let is_ninja = self.id == "ninja-skill-effects";
        let is_boss_cards = self.id == "auto-boss-cards";
        let is_camera = self.id == "camera-control";
        let is_pot = self.id == "auto-pot";
        let status = if self.error.as_ref().is_some_and(|(key, _)| key == "reload") {
            "Reload failed".into()
        } else if self.error.is_some() {
            "Not saved".into()
        } else if self.recording.is_some() {
            "Recording key".into()
        } else if self.editing.is_some() {
            "Editing".into()
        } else if self.action_editor.is_some() {
            "Editing macro".into()
        } else if let Some(key) = &self.saved {
            if matches!(key.as_str(), "Reload requested" | "Settings reloaded") {
                key.clone()
            } else if is_macro && self.class_fields["macro.idle"] == true {
                format!("Saved: {key} · Class macros are off")
            } else if running && live {
                format!("Applied live: {key}")
            } else {
                format!("Saved: {key}")
            }
        } else {
            "Auto-save on".into()
        };
        let reload_btn = (is_macro || (running && can_reload)).then(|| {
            let id = self.id.clone();
            let controller = self.controller.clone();
            div()
                .id("settings-reload-mod")
                .cursor_pointer()
                .text_xs()
                .px_2()
                .py_1()
                .rounded(px(6.))
                .bg(tint(p.ink, 0x0e))
                .border_1()
                .border_color(p.line())
                .when(is_macro, |button| {
                    button
                        .px_3()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(p.accent))
                        .bg(tint(p.accent, 0x15))
                        .border_color(tint(p.accent, 0x70))
                })
                .hover(move |d| d.bg(tint(p.ink, 0x18)))
                .child("Reload")
                .on_click(cx.listener(move |view, _, _, cx| {
                    if !view.finish_edit(cx) {
                        return;
                    }
                    view.discard_action(cx);
                    let result = controller
                        .lock()
                        .map_err(|_| anyhow::anyhow!("Toolbox settings are unavailable"))
                        .and_then(|c| {
                            if is_macro {
                                let data = c.read_settings(&id)?;
                                let classes = c.macro_classes();
                                let selected = view
                                    .selected_class
                                    .as_ref()
                                    .filter(|name| classes.contains(name));
                                let fields =
                                    selected.map(|name| c.macro_fields(name)).transpose()?;
                                view.selected_class = selected.cloned();
                                view.class_fields = fields.unwrap_or(Value::Null);
                                view.action_editor = None;
                                view.classes = classes;
                                view.data = data;
                                view.picker_open = false;
                                if c.snapshot().engine.is_none() || !c.can_reload_module(&id) {
                                    return Ok("Settings reloaded");
                                }
                            }
                            c.reload_module(&id)?;
                            Ok("Reload requested")
                        });
                    match result {
                        Ok(message) => {
                            view.error = None;
                            view.saved = Some(message.into());
                        }
                        Err(error) => {
                            view.error = Some(("reload".into(), format!("{error:#}")));
                        }
                    }
                    cx.notify();
                }))
        });
        let header = div()
            .flex()
            .flex_col()
            .gap(px(5.))
            .flex_shrink_0()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(px(23.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(if self.id == "macro-maker" { "Macro Maker".to_string() } else { self.name.clone() }),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .when(is_macro, |row| row.flex_row_reverse())
                            .when_some(reload_btn, |d, btn| d.child(btn))
                            .child(
                                div()
                                    .max_w(px(240.))
                                    .truncate()
                                    .text_xs()
                                    .px_2()
                                    .py_1()
                                    .rounded(px(6.))
                                    .bg(tint(p.ink, 0x0b))
                                    .border_1()
                                    .border_color(p.line())
                                    .text_color(rgb(if self.error.is_some() {
                                        p.error()
                                    } else {
                                        p.muted
                                    }))
                                    .child(status),
                            ),
                    ),
            )
            .child(div().text_xs().text_color(rgb(p.muted)).child(
                if is_macro {
                    "Click a key, press a new binding, then Enter to confirm or Esc to cancel. Use Save Macro for actions."
                } else if is_boss_cards {
                    "Turns on your best card bonuses when you get near a boss. If you are fighting, it waits until you finish."
                } else if is_pot {
                    "Don't know an item number? In the Toolbox chat channel in game, type \"pot id\" and a space, Shift + left-click the potion, then press Enter."
                } else if is_camera {
                    "Changes show in game right away. Your settings stay on, even after you die or change area."
                } else if Controller::mod_settings_apply_on_game_start(&self.id) {
                    "Changes save automatically. They apply the next time TERA starts, once every TERA client is closed."
                } else {
                    "Changes save automatically and apply live while connected. Use Reload after editing extra config files on disk."
                },
            ));
        let mut list = div()
            .id("mod-settings-scroll")
            .when(is_macro || is_ninja || is_pot || self.id == "ping-remover-legacy", |list| {
                list.track_scroll(&self.scroll).min_w_0()
            })
            .when(self.picker_open, |list| {
                list.on_scroll(cx.listener(|view, _, _, cx| {
                    view.picker_open = false;
                    cx.notify();
                }))
            })
            .min_h_0()
            .flex_1()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(px(if is_macro || is_ninja { 7. } else if is_camera || is_pot { 9. } else { 15. }));
        let mut index = 0;
        let mut class_section = 0;
        let is_pr = self.id == "ping-remover-legacy";
        if is_ninja {
            list = list.children(self.ninja_section(cx));
            index = 1;
        } else if is_boss_cards {
            list = list.children(self.boss_cards_section(cx));
            index = 1;
        } else if is_pot {
            list = list.children(self.pot_section(cx));
            index = 1;
        } else if is_camera {
            list = list.children(self.camera_section(cx));
            index = 1;
        }
        for &section in if is_ninja || is_boss_cards || is_camera || is_pot {
            &[][..]
        } else if is_pr {
            &Section::PR[..]
        } else {
            &Section::ALL[..]
        } {
            let switches = match section {
                Section::Switches if is_pr => Some(PR_SETTINGS),
                Section::Plugins => Some(PR_PLUGINS),
                _ => None,
            };
            let mut fields: Vec<(String, &Value)> = if let Some(keys) = switches {
                keys.iter()
                    .filter_map(|&(key, _)| {
                        self.field(key).filter(|v| v.is_boolean()).map(|v| (key.into(), v))
                    })
                    .collect()
            } else {
                self.data
                    .as_object()
                    .into_iter()
                    .flatten()
                    .filter(|(key, value)| {
                        !(is_macro && key.as_str() == "ahkPath")
                            && !(is_pr && matches!(key.as_str(), "usingVPN" | "pingRenewTimer"))
                            && Section::for_field(key, value) == section
                    })
                    .map(|(key, value)| (key.clone(), value))
                    .collect()
            };
            if self.id == "macro-maker" {
                fields.sort_by_key(|(key, _)| macro_order(key));
            }
            if fields.is_empty() {
                continue;
            }
            let mut card = div().flex().flex_col().flex_shrink_0().gap(px(7.)).child(
                div()
                    .px(px(1.))
                    .text_size(px(if is_pr { 16. } else { 11. }))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(if is_pr { p.ink } else { p.muted }))
                    .child(if is_macro || is_pr {
                        section.title(is_pr).to_string()
                    } else {
                        section.title(is_pr).to_uppercase()
                    }),
            );
            if is_pr {
                for pair in fields.chunks(2) {
                    card = card.child(self.pr_line(pair, &mut index, cx));
                    if let Some(plugin) = self.block_panel.filter(|&p| {
                        pair.iter().any(|(key, _)| self.block_plugin(key) == Some(p))
                    }) {
                        card = card.child(self.block_skills(plugin, &mut index, cx));
                    }
                }
                list = list.child(card);
                continue;
            }
            for (key, value) in fields {
                if self.id == "macro-maker" && REPEATER_MODES.contains(&key.as_str()) {
                    if key == REPEATER_MODES[0] {
                        let mut pair = div().flex().w_full().gap(px(10.)).flex_shrink_0();
                        for mode in REPEATER_MODES {
                            pair = pair.child(self.row(
                                mode,
                                &self.data[mode],
                                index,
                                mode_locked(&self.data, mode),
                                None,
                                cx,
                            ));
                            index += 2;
                        }
                        card = card.child(pair);
                    }
                } else {
                    let locked = self.id == "macro-maker"
                        && key == "repeaterStartSuspended"
                        && mode_locked(&self.data, &key);
                    card = card.child(self.row(&key, value, index, locked, None, cx));
                    index += 2;
                }
            }
            list = list.child(card);
            class_section += 1;
        }
        if self.id == "macro-maker" {
            list = list.children(self.classes_section(index, class_section, cx));
        }
        if index == 0 {
            list = list.child(
                div()
                    .text_sm()
                    .p_3()
                    .text_color(rgb(p.muted))
                    .child("This mod has no configurable options."),
            );
        }
        div()
            .id("native-settings")
            .size_full()
            .min_h_0()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(17.))
            .p_5()
            .when(is_macro || is_ninja, |page| page.py_3().gap(px(8.)))
            .when(is_boss_cards || is_camera || is_pot, |page| page.py_3().gap(px(14.)))
            .font_family("Segoe UI")
            .text_color(rgb(p.ink))
            .child(header)
            .child(if is_macro || is_ninja || is_pr || is_pot {
                self.scrollable_macros(list, cx).into_any_element()
            } else {
                list.into_any_element()
            })

    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn repeater_modes_lock_each_other_and_follow_the_master() {
        for (master, combat, toggle, expected) in [
            (true, false, false, [false, false]),
            (true, true, false, [false, true]),
            (true, false, true, [true, false]),
            (false, false, false, [true, true]),
            (false, true, false, [true, true]),
            (false, false, true, [true, true]),
        ] {
            let data = json!({"repeaterEnabled":master,"repeaterOnlyInCombat":combat,"toggleRepeaterKeyEnabled":toggle});
            assert_eq!(REPEATER_MODES.map(|key| mode_locked(&data, key)), expected);
            assert_eq!(
                mode_locked(&data, "repeaterStartSuspended"),
                !master || !toggle
            );
        }
    }
    #[test]
    fn ping_remover_labels_and_nested_toggles() {
        assert_eq!(
            Section::PR.map(|s| s.title(true)),
            ["PR Settings", "Plugins", "PR Values", "Diagnostics"]
        );
        assert_eq!(
            PR_SETTINGS.iter().map(|p| p.0).collect::<Vec<_>>(),
            ["enabled", "block", "jaunt", "printPing", "printJitter",
             "fakePing", "bpr", "predictAttack"]
        );
        assert_eq!(
            PR_PLUGINS.iter().map(|p| p.0).collect::<Vec<_>>(),
            ["easy_ohs", "lancer_auto_block.enabled", "zerk_auto_block.enabled",
             "lancer_entry_precast.enabled"]
        );
        assert_eq!(field_label("ping-remover-legacy", "maxAcceptedJitter"), "Max Accepted Jitter");
        for (key, expected) in [
            ("block", "Smooth Block"),
            ("bpr", "Boss Ping Remover"),
            ("easy_ohs", "Easy OHS"),
            ("lancer_auto_block.enabled", "Lancer Auto Block"),
            ("zerk_auto_block.enabled", "Zerk Auto Block"),
            ("lancer_entry_precast.enabled", "Lancer Entry Precast (Experimental, might cause issues)"),
        ] {
            assert_eq!(field_label("ping-remover-legacy", key), expected);
            assert!(Section::for_field(key, &json!(true)) == Section::Switches);
        }
    }
    #[test]
    fn macro_controls_have_readable_labels_and_grouping() {
        assert!(Section::for_field("repeaterEnabled", &json!(true)) == Section::Switches);
        assert_eq!(field_label("macro-maker", "repeaterEnabled"), "Repeater");
        assert_eq!(
            field_label("macro-maker", "toggleRepeaterKeyEnabled"),
            "Use Repeater Toggle Key"
        );
        let mut keys = [
            "repeaterOnlyInCombat",
            "enabled",
            "repeaterStartSuspended",
            "repeaterEnabled",
            "toggleRepeaterKeyEnabled",
        ];
        keys.sort_by_key(|key| macro_order(key));
        assert_eq!(
            keys,
            [
                "enabled",
                "repeaterEnabled",
                "repeaterOnlyInCombat",
                "toggleRepeaterKeyEnabled",
                "repeaterStartSuspended",
            ]
        );
        assert_eq!(preview("macro.key.1", &json!("shift+q")), "Shift+Q");
        assert_eq!(preview("macro.key.1", &json!("left-click")), "LMB");
        assert_eq!(preview("macro.key.1", &json!("")), "Key");
        let entry = "lancer_entry_precast.keyboard.block";
        assert_eq!(preview(entry, &json!("")), "Key");
        assert_eq!(preview(entry, &json!("RButton")), "RMB");
        assert_eq!(preview(entry, &json!("^+q")), "Ctrl+Shift+Q");
        assert_eq!(preview(entry, &json!("XButton1")), "Mouse 4");
        assert!(key_capture::is_binding(entry));
        assert!(!key_capture::is_binding("lancer_entry_precast.keyboard.enabled"));
        assert_eq!(
            field_label("macro-maker", "macro.toggle"),
            "Repeater Toggle Key"
        );
    }
    #[test]
    fn readable_field_names_preserve_abbreviations() {
        assert_eq!(label("showNpcId"), "Show NPC ID");
        assert_eq!(label("HTTPServerURL"), "HTTP server URL");
        assert_eq!(label("retry_delay_ms"), "Retry delay ms");
    }
    #[test]
    fn text_round_trips_and_json_cannot_replace_other_types() {
        assert_eq!(parse_value(&json!("a"), "  12  "), Ok(json!("  12  ")));
        assert_eq!(parse_value(&json!(1), "12"), Ok(json!(12)));
        assert!(parse_value(&json!(1), "null").is_err());
        assert!(parse_value(&json!([2]), "[]x").is_err());
        assert!(parse_value(&json!([2]), "{}").is_err());
        assert_eq!(parse_value(&json!([2]), r#"["item"]"#), Ok(json!(["item"])));
        assert_eq!(parse_value(&json!({}), r#"{"a":1}"#), Ok(json!({"a":1})));
    }
    #[test]
    fn group_and_preview_fields_without_displaying_secrets() {
        assert_eq!(preview("apiKey", &json!("hide-me")), "Hidden value");
        assert_eq!(preview("enabledIds", &json!([1, 2])), "2 items");
        assert!(Section::for_field("enabled", &json!(true)) == Section::Switches);
        assert!(Section::for_field("debugMode", &json!(true)) == Section::Diagnostics);
        assert!(Section::for_field("filters", &json!({})) == Section::Collections);
    }
}
