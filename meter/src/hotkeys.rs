//! Original HotkeysData bindings and copy presets, represented without WPF.
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
pub const ALT: u8 = 1;
pub const CTRL: u8 = 2;
pub const SHIFT: u8 = 4;
pub const WIN: u8 = 8;
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct Hotkey {
    pub key: String,
    pub modifiers: u8,
}
impl Default for Hotkey {
    fn default() -> Self {
        Self {
            key: "None".into(),
            modifiers: 0,
        }
    }
}
impl Hotkey {
    pub fn new(key: &str, modifiers: u8) -> Self {
        Self {
            key: key.into(),
            modifiers,
        }
    }
    pub fn code(&self) -> u16 {
        key_code(&self.key).unwrap_or(0)
    }
    pub fn matches(&self, code: u16, modifiers: u8) -> bool {
        self.code() != 0 && self.code() == code && self.modifiers == modifiers
    }
    pub fn label(&self) -> String {
        let mut values = Vec::new();
        for (flag, name) in [(CTRL, "Ctrl"), (SHIFT, "Shift"), (ALT, "Alt"), (WIN, "Win")] {
            if self.modifiers & flag != 0 {
                values.push(name.to_owned());
            }
        }
        values.push(self.key.clone());
        values.join("+")
    }
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CopyPreset {
    pub hotkey: Hotkey,
    pub header: String,
    pub content: String,
    pub low_dps_content: String,
    pub low_dps_threshold: f64,
    pub limit_name_length: usize,
    pub footer: String,
    pub order_by: String,
    pub descending: bool,
}
impl Default for CopyPreset {
    fn default() -> Self {
        Self {
            hotkey: Default::default(),
            header: String::new(),
            content: String::new(),
            low_dps_content: String::new(),
            low_dps_threshold: 0.,
            limit_name_length: 15,
            footer: String::new(),
            order_by: "damage_percentage".into(),
            descending: true,
        }
    }
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Hotkeys {
    pub topmost: Hotkey,
    pub paste: Hotkey,
    pub reset: Hotkey,
    pub reset_current: Hotkey,
    pub excel_save: Hotkey,
    pub click_through: Hotkey,
    pub copies: Vec<CopyPreset>,
    pub remove_alt_enter: bool,
}
impl Default for Hotkeys {
    fn default() -> Self {
        Self{topmost:Default::default(),paste:Hotkey::new("Home",0),reset:Hotkey::new("Delete",0),reset_current:Hotkey::new("Delete",CTRL),excel_save:Hotkey::new("Next",CTRL),click_through:Hotkey::new("PageUp",CTRL),remove_alt_enter:true,copies:vec![CopyPreset{hotkey:Hotkey::new("End",CTRL),header:"Damage Taken @ {encounter} {timer}:\\".into(),content:"[{class}] {name}: Hits: {hits_received} = {damage_received}; Death {deaths} = {death_duration} Aggro {aggro} = {aggro_duration}\\".into(),low_dps_content:"[{class}] {name}: Hits: {hits_received} = {damage_received}; Death {deaths} = {death_duration} Aggro {aggro} = {aggro_duration}\\".into(),low_dps_threshold:4.,order_by:"hits_received".into(),..Default::default()},CopyPreset{hotkey:Hotkey::new("End",SHIFT),header:"{encounter} {timer} ({enrage}) {partyDps}:\\".into(),content:"{class}: {name}: {global_dps} | {death_duration} - {deaths}\\".into(),limit_name_length:10,footer:"{debuff_list}\\".into(),..Default::default()}]}
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Topmost,
    Paste,
    Reset,
    ResetCurrent,
    ExcelSave,
    ClickThrough,
    Copy(usize),
    SuppressAltEnter,
}
impl Hotkeys {
    pub fn actions(&self, code: u16, modifiers: u8) -> Vec<Action> {
        let mut actions = Vec::new();
        for (binding, action) in [
            (&self.topmost, Action::Topmost),
            (&self.paste, Action::Paste),
            (&self.reset, Action::Reset),
            (&self.reset_current, Action::ResetCurrent),
            (&self.excel_save, Action::ExcelSave),
            (&self.click_through, Action::ClickThrough),
        ] {
            if binding.matches(code, modifiers) {
                actions.push(action);
                break;
            }
        }
        if actions.is_empty()
            && self.remove_alt_enter
            && code == 13
            && (modifiers == ALT || modifiers == ALT | CTRL)
        {
            actions.push(Action::SuppressAltEnter);
        }
        for (index, preset) in self.copies.iter().enumerate() {
            if preset.hotkey.matches(code, modifiers) {
                actions.push(Action::Copy(index));
            }
        }
        actions
    }
    pub fn import_xml(text: &str) -> Result<Self> {
        let xml = roxmltree::Document::parse(text).context("Invalid hotkeys.xml")?;
        let root = xml.root_element();
        anyhow::ensure!(root.has_tag_name("hotkeys"), "Expected hotkeys document");
        let mut result = Self::default();
        for (name, target, read_alt) in [
            ("topmost", &mut result.topmost, false),
            ("paste", &mut result.paste, false),
            ("reset", &mut result.reset, true),
            ("reset_current", &mut result.reset_current, true),
            ("excel_save", &mut result.excel_save, true),
            ("click_throu", &mut result.click_through, true),
        ] {
            if let Some(node) = root.children().find(|node| node.has_tag_name(name)) {
                *target = read_binding(node, read_alt)?;
            }
        }
        if let Some(copys) = root.children().find(|node| node.has_tag_name("copys")) {
            result.copies.clear();
            for node in copys.children().filter(|node| node.has_tag_name("copy")) {
                let mut preset = CopyPreset {
                    hotkey: read_binding(node, false)?,
                    ..Default::default()
                };
                if let Some(data) = node.children().find(|node| node.has_tag_name("string")) {
                    let get = |name: &str| {
                        data.children()
                            .find(|node| node.has_tag_name(name))
                            .and_then(|node| node.text())
                            .unwrap_or("")
                    };
                    preset.header = get("header").into();
                    preset.content = get("content").into();
                    preset.low_dps_content = get("low_dps_content").into();
                    preset.footer = get("footer").into();
                    preset.order_by = get("order_by").into();
                    preset.descending = get("order") != "ascending";
                    if !get("low_dps_threshold").is_empty() {
                        preset.low_dps_threshold = get("low_dps_threshold").parse()?;
                    }
                    if !get("limit_name_length").is_empty() {
                        preset.limit_name_length = get("limit_name_length").parse()?;
                    }
                }
                result.copies.push(preset);
            }
        }
        Ok(result)
    }
}
fn read_binding(node: roxmltree::Node<'_, '_>, read_alt: bool) -> Result<Hotkey> {
    let value = |name: &str| {
        node.children()
            .find(|node| node.has_tag_name(name))
            .and_then(|node| node.text())
            .unwrap_or("")
    };
    let mut modifiers = 0;
    for (name, flag) in [("ctrl", CTRL), ("shift", SHIFT), ("window", WIN)] {
        if value(name).eq_ignore_ascii_case("true") {
            modifiers |= flag;
        }
    }
    if read_alt && value("alt").eq_ignore_ascii_case("true") {
        modifiers |= ALT;
    }
    let key = value("key").to_owned();
    anyhow::ensure!(key_code(&key).is_some(), "Unknown hotkey {key}");
    Ok(Hotkey { key, modifiers })
}
pub fn key_code(name: &str) -> Option<u16> {
    let key = name.to_ascii_lowercase();
    Some(match key.as_str() {
        "none" | "" => 0,
        "back" | "backspace" => 8,
        "tab" => 9,
        "enter" | "return" => 13,
        "pause" => 19,
        "capital" | "capslock" => 20,
        "escape" | "esc" => 27,
        "space" => 32,
        "pageup" | "prior" | "pgup" => 33,
        "pagedown" | "next" | "pgdn" => 34,
        "end" => 35,
        "home" => 36,
        "left" => 37,
        "up" => 38,
        "right" => 39,
        "down" => 40,
        "insert" => 45,
        "delete" => 46,
        "lwin" => 91,
        "rwin" => 92,
        "multiply" => 106,
        "add" => 107,
        "subtract" => 109,
        "decimal" => 110,
        "divide" => 111,
        _ => {
            if key.len() == 1 && key.as_bytes()[0].is_ascii_alphanumeric() {
                u16::from(key.as_bytes()[0].to_ascii_uppercase())
            } else if let Some(number) = key
                .strip_prefix('f')
                .and_then(|s| s.parse::<u16>().ok())
                .filter(|n| (1..=24).contains(n))
            {
                111 + number
            } else if let Some(number) = key
                .strip_prefix("numpad")
                .and_then(|s| s.parse::<u16>().ok())
                .filter(|n| *n <= 9)
            {
                96 + number
            } else if let Some(number) = key
                .strip_prefix('d')
                .and_then(|s| s.parse::<u16>().ok())
                .filter(|n| *n <= 9)
            {
                48 + number
            } else {
                return None;
            }
        }
    })
}
