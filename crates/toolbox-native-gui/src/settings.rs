use crate::slate;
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
mod auto_pet;
mod auto_pot;

#[derive(Clone, Copy, PartialEq)]
struct Colors {
    ink: u32,
    muted: u32,
    accent: u32,
    /// Shown in the launcher, not in the window over the game.
    slate: bool,
}
impl Colors {
    /// The first over the game, the second in the launcher.
    fn pick<T>(self, game: T, slate: T) -> T {
        if self.slate { slate } else { game }
    }
    fn edge(self) -> gpui::Hsla {
        self.pick(tint(self.ink, 0x32), rgb(slate::rule()).into())
    }
    fn line(self) -> gpui::Hsla {
        self.pick(tint(self.ink, 0x20), slate::hairline())
    }
    /// The edge and fill of a box that is typed in.
    fn field(self, game: u32) -> gpui::Hsla {
        self.pick(tint(self.ink, game), rgb(slate::input_bg()).into())
    }
    fn field_edge(self) -> gpui::Hsla {
        self.pick(tint(self.ink, 0x32), rgb(slate::input_edge()).into())
    }
    /// The edge and fill of a card. In the launcher its switch tells whether it is on.
    fn card_edge(self, on: bool, game: u32) -> gpui::Hsla {
        let game = if on { tint(self.accent, game) } else { tint(self.ink, 0x32) };
        self.pick(game, rgb(slate::raised_edge()).into())
    }
    fn card(self, on: bool, game: u32) -> gpui::Hsla {
        self.pick(tint(if on { self.accent } else { self.ink }, game), rgb(slate::raised()).into())
    }
    /// The edge and fill of something that can be chosen.
    fn choice_edge(self, on: bool) -> gpui::Hsla {
        let game = if on { tint(self.accent, 0xa8) } else { tint(self.ink, 0x32) };
        self.pick(game, rgb(if on { slate::peach_edge() } else { slate::rule() }).into())
    }
    fn choice(self, on: bool) -> gpui::Hsla {
        let game = if on { tint(self.accent, 0x30) } else { tint(self.ink, 0x06) };
        self.pick(game, if on { rgb(slate::peach()).into() } else { gpui::transparent_black() })
    }
    /// What the mouse is over.
    fn hover(self, on: bool, game: u32) -> gpui::Hsla {
        self.pick(tint(self.accent, game), if on { rgb(slate::peach_well()).into() } else { slate::wash() })
    }
    /// What the keyboard is on.
    fn focus(self, style: gpui::StyleRefinement) -> gpui::StyleRefinement {
        if self.slate { slate::ring(style) } else { style.border_color(rgb(self.accent)) }
    }
    fn error(self) -> u32 {
        if self.slate {
            slate::bad()
        } else if self.ink > 0x808080 {
            0xffac9c
        } else {
            0x8b3027
        }
    }
}
fn tint(color: u32, alpha: u32) -> gpui::Hsla {
    rgba(color << 8 | alpha).into()
}
trait Small: Styled {
    /// The size of tips and notes.
    fn small(self, p: Colors) -> Self {
        if p.slate { self.text_size(px(13.)).line_height(px(19.)) } else { self.text_xs() }
    }
}
impl<T: Styled> Small for T {}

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
    let switches: &[&[cards::Switch]] = match module {
        "fps-utils" => &fps::SWITCHES,
        "tera-guide" => &[&guide::SWITCHES],
        "ngsp_100" => &[ngsp::SWITCHES],
        "true-everful-nostrum" => &[nostrum::SWITCHES],
        "achievement-tracker" => &[achievements::SWITCHES],
        "auto-ice-lances" => &[auto_ice_lances::SWITCHES],
        "warrior-scythe-counter" => &[scythe::SWITCHES],
        "pinger.js" => &[pinger::SWITCHES],
        _ => &[],
    };
    let switch = switches.iter().copied().flatten().find(|(name, ..)| *name == key);
    if let Some(name) = match module {
        "auto-pot" => auto_pot::saved_label(key),
        "camera-control" => camera::saved_label(key),
        "translate-chat" => translate::saved_label(key),
        "translate-chat-ai" => translate_ai::saved_label(key),
        "true-everful-nostrum" if key == nostrum::CHOICE => Some(nostrum::CHOICE_TITLE),
        "priest-colors" if key == priest::CHOICE => Some(priest::CHOICE_TITLE),
        "warrior-edge-ui" => edge::saved_label(key),
        _ => switch.map(|(_, title, _)| *title),
    }
    .or_else(|| camera::dial(module, key).map(|dial| dial.label))
    {
        return name.into();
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
    ("sorc_arcane_pulse", "Sorc Arcane Pulse"),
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
    last_logged_in_class: Option<String>,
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
    fps: fps::Page,
    guide: guide::Page,
    edge: edge::Page,
    notify: notify::Page,
    ai: translate_ai::Page,
    macros: macro_page::Page,
    /// The Translate Chat setting whose list of languages is open.
    language_menu: Option<&'static str>,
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
        let (classes, selected_class, last_logged_in_class, class_fields) = if id == "macro-maker" {
            let c = controller.lock().unwrap();
            let classes = c.macro_classes();
            let logged_in = c.logged_in_class().map(str::to_owned);
            let loaded = logged_in
                .as_ref()
                .filter(|class| classes.contains(class))
                .and_then(|class| c.macro_fields(class).ok().map(|fields| (class.clone(), fields)));
            match loaded {
                Some((class, fields)) => (classes, Some(class), logged_in, fields),
                None => (classes, None, logged_in, Value::Null),
            }
        } else {
            (Vec::new(), None, None, Value::Null)
        };
        let boss_cards_collections = if id == "auto-boss-cards" {
            controller.lock().unwrap().read_boss_cards_collections()
        } else {
            Vec::new()
        };
        let fps = if id == "fps-utils" {
            fps::Page::load(controller.lock().unwrap().fps_names())
        } else {
            fps::Page::default()
        };
        Ok(cx.new(move |cx: &mut Context<Self>| {
            let input = cx.new(|cx| TextField::new("Enter a value", cx));
            cx.subscribe(&input, |view, _, event, cx| {
                match event {
                    TextEvent::Changed(text) => {
                        // Ignore deferred notifications from a previously active field.
                        let typing = |_: &String| view.input.read(cx).text == *text;
                        let Some(key) = view.editing.clone().filter(typing) else { return };
                        match key.as_str() {
                            fps::SEARCH => view.fps_search(text, cx),
                            guide::SEARCH => view.guide_search(text, cx),
                            notify::SEARCH => view.notify_search(text, cx),
                            translate_ai::FIND_MODEL => view.ai_find_model(text, cx),
                            _ => {}
                        }
                        if view.error.is_some() {
                            view.error = view.typing_error(&key, text).map(|error| (key, error));
                            cx.notify();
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
                selected_class,
                last_logged_in_class,
                class_fields,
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
                fps,
                guide: Default::default(),
                edge: Default::default(),
                notify: Default::default(),
                ai: Default::default(),
                macros: macro_page::Page::new(cx),
                language_menu: None,
                boss_cards_bounds: Default::default(),
                colors: Colors {
                    ink: 0xf4f6f9,
                    muted: 0xced5df,
                    accent: 0x80bdf0,
                    slate: false,
                },
                focus: BTreeMap::new(),
                discard_focus: cx.focus_handle(),
                restore_focus: None,
                blur_registered: false,
            };
            view.load_potions();
            view.fps_refresh(cx);
            view.guide_voices(cx);
            view.notify_names(cx);
            view.ai_refresh(cx);
            view
        }))
    }

    pub fn set_appearance(&mut self, ink: u32, muted: u32, accent: u32, cx: &mut Context<Self>) {
        self.use_colors(Colors { ink, muted, accent, slate: false }, cx);
    }
    fn use_colors(&mut self, next: Colors, cx: &mut Context<Self>) {
        if self.colors != next {
            self.colors = next;
            self.guide.rows.clear();
            cx.notify();
        }
    }
    pub(crate) fn is_editing(&self) -> bool {
        self.editing.is_some()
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
        if self.id == "tera-guide" {
            return guide::field(&self.data, key);
        }
        if self.id == "translate-chat-ai" {
            return translate_ai::field(&self.data, key);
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
                } else if let Some(action) = fps::switch(key).filter(|_| self.id == "fps-utils") {
                    c.fps_action(&action)
                } else if let Some(action) = guide::switch(key, &value).filter(|_| self.id == "tera-guide") {
                    c.guide_action(&action)
                } else if self.id == "translate-chat-ai" {
                    c.edit_translate_ai(key, |data| toolbox_native::translate_ai::options::set(data, key, value))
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
    /// Runs a change made on a mod's own page, then shows that it was saved or why not.
    fn save(
        &mut self,
        key: &str,
        label: &str,
        change: impl FnOnce(&mut Controller) -> anyhow::Result<Value>,
        cx: &mut Context<Self>,
    ) -> Option<Value> {
        let result = self
            .controller
            .lock()
            .map_err(|_| anyhow::anyhow!("Toolbox settings are unavailable"))
            .and_then(|mut c| change(&mut c));
        cx.notify();
        match result {
            Ok(saved) => {
                self.error = None;
                self.saved = Some(label.into());
                Some(saved)
            }
            Err(error) => {
                self.error = Some((key.into(), format!("{error:#}.")));
                None
            }
        }
    }
    /// Shows why a value was not saved.
    fn refuse(&mut self, key: &str, message: String, cx: &mut Context<Self>) -> bool {
        self.error = Some((key.into(), message));
        cx.notify();
        false
    }
    /// Reads what was typed into a plain field.
    fn parse_field(&self, key: &str, old: &Value, raw: &str) -> Result<Value, String> {
        let value = parse_value(old, raw)?;
        if self.id == "ping-remover-legacy"
            && key == "pb"
            && !value.as_f64().is_some_and(|n| (210.0..=420.0).contains(&n))
        {
            return Err("PB speed should be between 210 and 420.".into());
        }
        Ok(value)
    }
    /// What is wrong with the text typed so far.
    fn typing_error(&self, key: &str, text: &str) -> Option<String> {
        let error = if ninja::is_ninja_key(key) {
            return ninja::validate_edit(key, text).err();
        } else if boss_cards::is_mresist_key(key) {
            return boss_cards::validate_mresist(text).err();
        } else if auto_pot::is_box(&self.id, key) {
            auto_pot::validate(key, text).err()
        } else if fps::is_box(&self.id, key) {
            fps::validate(key, text).err()
        } else if notify::is_box(&self.id, key) {
            notify::validate(key, text).err()
        } else if translate_ai::is_box(&self.id, key) {
            translate_ai::validate(key, text).err()
        } else if let Some(dial) = camera::dial(&self.id, key) {
            dial.parse(text).err()
        } else {
            return self.parse_field(key, self.field(key)?, text).err();
        };
        // These boxes may be left empty.
        error.filter(|_| !text.trim().is_empty())
    }
    /// Saves what was typed into a box. If it is refused, `error` says why.
    fn commit(&mut self, key: &str, raw: &str, cx: &mut Context<Self>) -> bool {
        if ninja::is_ninja_key(key) {
            self.ninja_commit_edit(key, raw, cx)
        } else if boss_cards::is_mresist_key(key) {
            self.boss_cards_commit_mresist(raw, cx)
        } else if auto_pot::is_box(&self.id, key) {
            self.pot_commit(key, raw, cx)
        } else if fps::is_box(&self.id, key) {
            self.fps_commit(key, raw, cx)
        } else if notify::is_box(&self.id, key) {
            self.notify_commit(key, raw, cx)
        } else if translate_ai::is_box(&self.id, key) {
            self.ai_commit(key, raw, cx)
        } else if key == guide::SEARCH {
            // Searching saves nothing.
            true
        } else if let Some(dial) = camera::dial(&self.id, key) {
            self.camera_commit(dial, raw, cx)
        } else {
            let value = match self.field(key) {
                Some(old) => self.parse_field(key, old, raw),
                None => Err("This setting is no longer available.".into()),
            };
            match value {
                Ok(value) => self.persist(key, value, cx),
                Err(message) => self.refuse(key, message, cx),
            }
        }
    }
    /// Flush the active editor even if its Enter/blur event has not been delivered yet.
    /// Re-read the actual input entity and complete the write before allowing the tab to close.
    pub fn finish_edit(&mut self, cx: &mut Context<Self>) -> bool {
        // Only Enter commits a recorded binding, never blur or a page change.
        self.cancel_recording(cx);
        if let Some(key) = self.editing.clone() {
            let raw = self.input.read(cx).text.clone();
            if !self.commit(&key, &raw, cx) {
                return false;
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
    /// Finishes the active edit before something else is pressed. If that fails,
    /// the box keeps the keyboard.
    fn finish_or_refocus(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let done = self.finish_edit(cx);
        if !done && self.editing.is_some() {
            self.input.read(cx).focus.clone().focus(window, cx);
        }
        done
    }
    fn activate(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        let retrying_this_switch = self.retry.as_ref().is_some_and(|(id, _)| id == key);
        if !self.finish_or_refocus(window, cx) {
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
        if self.id == "macro-maker" {
            let logged_in = self
                .controller
                .lock()
                .ok()
                .and_then(|c| c.logged_in_class().map(str::to_owned));
            if logged_in != self.last_logged_in_class {
                self.last_logged_in_class = logged_in.clone();
                if let Some(class) = logged_in {
                    if self.action_editor.is_none() && self.recording.is_none() {
                        if let Ok(c) = self.controller.lock() {
                            let classes = c.macro_classes();
                            self.classes = classes;
                            if self.classes.contains(&class)
                                && self.selected_class.as_deref() != Some(class.as_str())
                            {
                                if let Ok(fields) = c.macro_fields(&class) {
                                    self.selected_class = Some(class);
                                    self.class_fields = fields;
                                    self.picker_open = false;
                                    self.error = None;
                                    self.saved = None;
                                    cx.notify();
                                }
                            }
                        }
                    }
                }
            }
        }
        let before = (self.potions.clone(), self.potions_error.clone());
        self.ai_refresh(cx);
        self.fps_refresh(cx);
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
        let compact = matches!(self.id.as_str(), "ping-remover-legacy" | "fps-utils" | "tera-guide" | "ngsp_100" | "true-everful-nostrum" | "translate-chat" | "translate-chat-ai" | "achievement-tracker" | "auto-ice-lances" | "warrior-scythe-counter" | "pinger.js")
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
                .rounded(px(p.pick(6., 9.)))
                .border_1()
                .border_color(rgb(if invalid { p.error() } else { p.accent }))
                .bg(p.field(0x06))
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
        let press = key.to_string();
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
            .when(p.slate, |b| {
                if on.is_some() {
                    let clear = gpui::transparent_black();
                    b.px(px(6.)).mx(px(-6.)).gap(px(10.)).rounded_full().border_color(clear).bg(clear)
                } else {
                    b.min_h(px(37.)).px(px(11.)).border_color(p.field_edge()).bg(p.field(0))
                }
            })
            .when(locked && !value.is_boolean(), |b| b.opacity(0.4))
            .when(!locked, |b| {
                let b = b
                    .hover(move |s| {
                        if p.slate {
                            return if on.is_some() { s } else { s.border_color(rgb(p.muted)) };
                        }
                        s.bg(tint(p.accent, 0x20))
                            .border_color(tint(p.accent, 0xb3))
                    })
                    .focus_visible(move |s| p.focus(s))
                    .cursor_pointer();
                cards::on_press(b, move |view, window, cx| view.activate(&press, window, cx), cx)
            });
        if let Some(on) = on {
            button
                .min_w(px(if compact { 78. } else { 92. }))
                .flex_shrink_0()
                .justify_between()
                .when(p.slate, |b| {
                    b.justify_end().font_weight(FontWeight::MEDIUM).text_color(rgb(if on { p.accent } else { p.muted }))
                })
                .child(div().text_sm().child(if key.starts_with("macro.repeat.") {
                    "Repeater"
                } else if key.starts_with("macro.active.") {
                    "Macro"
                } else if on {
                    "On"
                } else {
                    "Off"
                }))
                .child(if p.slate {
                    slate::switch(SharedString::from(format!("knob-{key}")), on).into_any_element()
                } else {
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
                        .child(div().size(px(15.)).rounded_full().bg(rgb(p.ink)))
                        .into_any_element()
                })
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
                        .small(p)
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
            .rounded(px(p.pick(11., 14.)))
            .border_1()
            .border_color(if (editing || recording) && p.slate {
                rgb(slate::peach_edge()).into()
            } else {
                p.card_edge(editing || recording || value.as_bool() == Some(true), 0x86)
            })
            .bg(if editing || recording || value.as_bool() == Some(true) {
                p.card(true, 0x1c)
            } else {
                p.card(false, 0x08)
            })
            .when(p.slate, |row| row.px(px(16.)).py(px(8.)).justify_center())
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
                .small(p)
                .rounded(px(5.))
                .border_1()
                .border_color(p.edge())
                .cursor_pointer()
                .when(p.slate, |button| button.px(px(12.)).rounded_full())
                .focus_visible(move |s| p.focus(s))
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
                            .small(p)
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
                    .small(p)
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
mod aacoin;
mod achievements;
mod auto_ice_lances;
mod edge;
mod scythe;
mod actions;
mod key_capture;
mod macro_page;
pub(crate) use key_capture::pressed_key;
mod boss_cards;
mod broker;
mod camera;
mod cards;
mod classes;
mod fps;
mod guide;
mod ngsp;
mod ninja;
mod nostrum;
mod notify;
mod pinger;
mod priest;
#[cfg(all(test, feature = "ui-verify"))]
mod page_test;
mod scrollbar;
mod swapper;
mod translate;
mod translate_ai;
impl SettingsWindow {
    /// The name above the page. Some mods call themselves something shorter.
    pub fn title(&self) -> String {
        match self.id.as_str() {
            "macro-maker" => "Macro Maker".to_string(),
            "aacoin" => "Auto Adventure Coin".to_string(),
            "ngsp_100" => "NGSP".to_string(),
            "translate-chat" => "Translate Chat".to_string(),
            "translate-chat-ai" => "Translate Chat AI".to_string(),
            "achievement-tracker" => "Achievement Tracker".to_string(),
            "auto-ice-lances" => "Salchy Auto Ice Lances".to_string(),
            "warrior-scythe-counter" => "Warrior Scythe Counter".to_string(),
            "warrior-edge-ui" => "Warrior Edge UI".to_string(),
            "battle-notify" => "Battle Notify".to_string(),
            "pinger.js" => "Pinger".to_string(),
            "tera-guide" => "TERA Guide".to_string(),
            _ => self.name.clone(),
        }
    }
    /// What the mod does, in a sentence below its name.
    fn about(&self) -> &'static str {
        match self.id.as_str() {
            "macro-maker" => "Click a key, press a new binding, then Enter to confirm or Esc to cancel. Use Save Macro for actions.",
            "auto-boss-cards" => "Turns on your best card bonuses when you get near a boss. If you are fighting, it waits until you finish.",
            "auto-pot" => "Don't know an item number? In the Toolbox chat channel in game, type \"pot id\" and a space, Shift + left-click the potion, then press Enter.",
            "auto-pet" => "Summons and feeds your pet for you.",
            "true-everful-nostrum" => "Takes nostrum for you before its buff runs out. You need the nostrum or noctenium from Elite status or TERA Club, on your premium item bar.",
            "fps-utils" => "Hides things you don't need to see, so the game runs smoother. Changes show in game right away.",
            "tera-guide" => "In game, type \"guide\" in the Toolbox chat channel to turn the guide on or off. Changes here show in game right away.",
            "broker-watcher" => "Keeps checking the Trade Broker for items you want, and tells you when one is for sale.",
            "ngsp_100" => "Shows your skills right away instead of waiting for the server, so the game feels smoother with a high ping.",
            "translate-chat" => "Translates chat while you play, using Google Translate. The messages are sent to Google for this.",
            "translate-chat-ai" => "Translates chat while you play, with translation sites or AI. Messages are sent to the service you choose.",
            "achievement-tracker" => "Tells you each time you get closer to finishing an achievement.",
            "aacoin" => "Automatically uses 400-point Adventure Coin items when your Adventure Coins drop below your threshold.",
            "auto-ice-lances" => "Automatically casts Ice Lances aimed at the boss while casting other Sorcerer skills.",
            "warrior-scythe-counter" => "Counts how many of your Scythes and Aerial Scythes hit during Deadly Gamble.",
            "battle-notify" => "Tells you in game when a skill is ready, a buff runs out, and more. Changes work right away.",
            "pinger.js" => "Shows your ping in game, and tells you how good your connection is.",
            "warrior-edge-ui" => "Shows your Warrior's edge in a small window over the game. Changes show in game right away.",
            "priest-colors" => "Gives the Priest's skills new colors. Only you see them.",
            "emulator-swapper" => "Turns on Ping Remover or NGSP for you, depending on the class you log in to.",
            "camera-control" => "Changes show in game right away. Your settings stay on, even after you die or change area.",
            id if Controller::mod_settings_apply_on_game_start(id) => {
                "Changes save automatically. They apply the next time TERA starts, once every TERA client is closed."
            }
            _ => "Changes save automatically and apply live while connected. Use Reload after editing extra config files on disk.",
        }
    }
    /// Whether what was changed is saved, or what is going on instead.
    fn status(&self, cx: &App) -> String {
        let is_macro = self.id == "macro-maker";
        if self.error.as_ref().is_some_and(|(key, _)| key == "reload") {
            "Reload failed".into()
        } else if self.error.is_some() {
            "Not saved".into()
        } else if self.recording.is_some() {
            "Recording key".into()
        } else if self.editing.is_some() {
            "Editing".into()
        } else if self.action_editor.as_ref().is_some_and(|editor| !editor.is_saved(cx)) {
            "Editing macro".into()
        } else if let Some(key) = &self.saved {
            if matches!(key.as_str(), "Reload requested" | "Settings reloaded") {
                key.clone()
            } else if is_macro && self.class_fields["macro.idle"] == true {
                format!("Saved: {key} · Class macros are off")
            } else if Controller::mod_settings_apply_live(&self.id) && self.runs() {
                format!("Applied live: {key}")
            } else {
                format!("Saved: {key}")
            }
        } else {
            "Auto-save on".into()
        }
    }
    fn runs(&self) -> bool {
        self.controller.lock().unwrap().snapshot().engine.is_some()
    }
    /// The button that reads the mod's settings again, for the mods that can.
    fn reload_button(&self, cx: &mut Context<Self>) -> Option<gpui::Stateful<gpui::Div>> {
        let p = self.colors;
        let is_macro = self.id == "macro-maker";
        let can_reload = || {
            let c = self.controller.lock().unwrap();
            c.snapshot().engine.is_some() && c.can_reload_module(&self.id)
        };
        (is_macro || can_reload()).then(|| {
            let id = self.id.clone();
            let controller = self.controller.clone();
            let button = if p.slate {
                slate::button("settings-reload-mod", slate::Kind::Outline, true).child(slate::icon("refresh", slate::ink(), 16.))
            } else {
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
            };
            button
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
        })
    }
    /// What stands beside the mod's name in the launcher.
    pub fn heading_tools(&mut self, cx: &mut Context<Self>) -> Vec<gpui::AnyElement> {
        let ink = if self.error.is_some() { slate::bad() } else { slate::muted() };
        let status = div()
            .min_w_0()
            .truncate()
            .text_size(px(13.))
            .text_color(rgb(ink))
            .child(self.status(cx))
            .into_any_element();
        [Some(status), self.reload_button(cx).map(IntoElement::into_any_element)].into_iter().flatten().collect()
    }
    /// Shows the page the way the launcher looks. The launcher draws the name itself.
    pub fn set_slate(&mut self, cx: &mut Context<Self>) {
        self.use_colors(Colors { ink: slate::ink(), muted: slate::muted(), accent: slate::rust(), slate: true }, cx);
    }
}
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
        let mut keys: Vec<String> = [&self.data, &self.class_fields]
            .into_iter()
            .filter_map(Value::as_object)
            .flat_map(|fields| fields.keys().cloned())
            .collect();
        match self.id.as_str() {
            "auto-pot" => keys.extend(auto_pot::focus_keys(&self.potions)),
            "fps-utils" => keys.extend(fps::BOXES.map(str::to_owned)),
            "battle-notify" => keys.extend(notify::BOXES.map(str::to_owned)),
            "translate-chat-ai" => keys.extend(translate_ai::focus_keys()),
            "tera-guide" => keys.extend([guide::SEARCH, guide::SPEAK].map(str::to_owned)),
            "ping-remover-legacy" => {
                if self.block_panel.is_some_and(|plugin| self.data[plugin]["enabled"] != true) {
                    self.block_panel = None;
                }
                if let Some(plugin) = self.block_panel {
                    keys.extend(block_settings::fields(&self.data, plugin));
                }
                for &(key, _) in PR_PLUGINS {
                    keys.extend(self.block_plugin(key).map(str::to_owned));
                    keys.extend(self.field(key).map(|_| key.to_owned()));
                }
            }
            _ => {}
        }
        for key in keys {
            self.focus.entry(key).or_insert_with(|| cx.focus_handle());
        }
        if let Some(key) = self.restore_focus.take() {
            if let Some(target) = self.focus.get(&key) {
                target.focus(window, cx);
            }
        }
        if self.id == "macro-maker" && self.colors.slate {
            self.macro_page(window, cx)
        } else {
            self.page(cx)
        }
    }
}
impl SettingsWindow {
    /// The page of any mod. In the launcher Macro Maker has one of its own.
    fn page(&mut self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let p = self.colors;
        let state = self.controller.lock().unwrap().snapshot();
        let (running, modules, incomplete) = (state.engine.is_some(), state.modules, state.incomplete);
        let loaded = |id: &str| modules.iter().any(|module| module.id == id && module.enabled);
        let is_macro = self.id == "macro-maker";
        let is_ninja = self.id == "ninja-skill-effects";
        let is_boss_cards = self.id == "auto-boss-cards";
        let is_pr = self.id == "ping-remover-legacy";
        let header = div()
            .flex()
            .flex_col()
            .gap(px(5.))
            .flex_shrink_0()
            // The launcher has the name and these two at the top of the page.
            .when(!p.slate, |header| header.child(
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
                            .child(self.title()),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .when(is_macro, |row| row.flex_row_reverse())
                            .when_some(self.reload_button(cx), |d, btn| d.child(btn))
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
                                    .child(self.status(cx)),
                            ),
                    ),
            ))
            .child(
                div()
                    .text_xs()
                    .when(p.slate, |about| about.text_size(px(14.)).line_height(px(21.)))
                    .text_color(rgb(p.muted))
                    .child(self.about()),
            );
        let on = loaded(&self.id) && self.data["enabled"] == true;
        // Some mods can be turned back on in chat without a restart. My Mods cannot do that.
        let by_chat = running && loaded(&self.id);
        if self.id == "warrior-edge-ui" {
            self.edge_look();
        }
        // A page made for this mod. Other mods get a plain list of their settings.
        let own_page = match self.id.as_str() {
            "ninja-skill-effects" => Some(self.ninja_section(cx)),
            "auto-boss-cards" => Some(self.boss_cards_section(cx)),
            "auto-pot" => Some(self.pot_section(cx)),
            "auto-pet" => Some(self.pet_section(cx)),
            "true-everful-nostrum" => Some(self.nostrum_section(on, cx)),
            "fps-utils" => Some(self.fps_section(cx)),
            "tera-guide" => Some(self.guide_section(on, cx)),
            "broker-watcher" => Some(self.broker_section(on, by_chat, cx)),
            "ngsp_100" => Some(self.ngsp_section(on, by_chat, loaded("ping-remover-legacy"), cx)),
            "translate-chat" => Some(self.translate_section(on, cx)),
            "translate-chat-ai" => Some(self.ai_section(on, cx)),
            "achievement-tracker" => Some(self.achievements_section(on, cx)),
            "aacoin" => Some(self.aacoin_section(loaded(&self.id), cx)),
            "auto-ice-lances" => Some(self.auto_ice_lances_section(on, cx)),
            "warrior-scythe-counter" => Some(self.scythe_section(on, cx)),
            "warrior-edge-ui" => Some(self.edge_section(loaded(&self.id), cx)),
            "battle-notify" => Some(self.notify_section(loaded(&self.id), cx)),
            "pinger.js" => Some(self.pinger_section(on, by_chat, cx)),
            "emulator-swapper" => {
                let status = |id: &str| {
                    if !modules.iter().any(|module| module.id == id) {
                        swapper::EmulatorStatus::Removed
                    } else if incomplete.contains_key(id) {
                        swapper::EmulatorStatus::MissingFiles
                    } else {
                        swapper::EmulatorStatus::Ready
                    }
                };
                Some(self.swapper_section(on, status, cx))
            }
            "camera-control" => Some(self.camera_section(cx)),
            "priest-colors" => Some(self.priest_section(loaded(&self.id), cx)),
            _ => None,
        };
        let is_plain = own_page.is_none();
        let is_cards = !is_plain && !is_ninja && !is_boss_cards;
        let tabs = match self.id.as_str() {
            "fps-utils" => Some(self.fps_tabs(cx)),
            "tera-guide" => Some(self.guide_tabs(cx)),
            "battle-notify" => Some(self.notify_tabs(cx)),
            "translate-chat-ai" => Some(self.ai_tabs(cx)),
            _ => None,
        };
        // Pages with their own scroll bar.
        let scrolls = p.slate
            || is_macro
            || is_pr
            || is_ninja
            || is_cards && !matches!(self.id.as_str(), "camera-control" | "auto-pet");
        let mut list = div()
            .id("mod-settings-scroll")
            .when(scrolls, |list| {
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
            .gap(px(if is_macro || is_ninja { 7. } else if is_cards { 9. } else { 15. }));
        let mut index = usize::from(!is_plain);
        let mut class_section = 0;
        list = list.children(own_page.into_iter().flatten());
        for &section in if !is_plain {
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
                    .text_size(px(if p.slate { 17. } else if is_pr { 16. } else { 11. }))
                    .font_weight(p.pick(FontWeight::MEDIUM, FontWeight::SEMIBOLD))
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
            .when(is_boss_cards || is_cards, |page| page.py_3().gap(px(14.)))
            // The launcher keeps the space around the page.
            .when(p.slate, |page| page.p_0().gap(px(14.)))
            .font_family("Segoe UI")
            .text_color(rgb(p.ink))
            .child(header)
            .children(tabs)
            .child(if scrolls {
                self.scrollable_macros(list, cx).into_any_element()
            } else {
                list.into_any_element()
            })
            .into_any_element()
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
            ["easy_ohs", "sorc_arcane_pulse", "lancer_auto_block.enabled",
             "zerk_auto_block.enabled", "lancer_entry_precast.enabled"]
        );
        assert_eq!(field_label("ping-remover-legacy", "maxAcceptedJitter"), "Max Accepted Jitter");
        for (key, expected) in [
            ("block", "Smooth Block"),
            ("bpr", "Boss Ping Remover"),
            ("easy_ohs", "Easy OHS"),
            ("sorc_arcane_pulse", "Sorc Arcane Pulse"),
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
