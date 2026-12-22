//! TCC's settings, saved in the same `tcc-settings.json` shape the original used,
//! so an old settings file keeps working.
use crate::enums::*;
use anyhow::{Context, Result};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;
use std::{collections::BTreeMap, path::Path};

/// A point the way .NET saves it: `"0.4,0.7"`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Point { pub x: f64, pub y: f64 }
impl Serialize for Point {
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        serializer.serialize_str(&format!("{},{}", self.x, self.y))
    }
}
impl<'de> Deserialize<'de> for Point {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        let value = Value::deserialize(deserializer)?;
        let read = |v: &Value| v.as_f64().or_else(|| v.as_str().and_then(|s| s.trim().parse().ok()));
        let point = match &value {
            Value::String(text) => text.split_once([',', ';']).and_then(|(x, y)| Some(Point { x: x.trim().parse().ok()?, y: y.trim().parse().ok()? })),
            Value::Object(map) => Some(Point { x: map.get("X").and_then(read).unwrap_or(0.), y: map.get("Y").and_then(read).unwrap_or(0.) }),
            _ => None,
        }.filter(|p| p.x.is_finite() && p.y.is_finite());
        Ok(point.unwrap_or_default())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct Place { pub position: Point, pub buttons: ButtonsPosition }
impl Default for Place {
    fn default() -> Self { Self { position: Point::default(), buttons: ButtonsPosition::Above } }
}
/// Where a window sits for each class. Coordinates are a fraction of the game's screen.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct Positions { pub classes: BTreeMap<String, Place> }
impl Default for Positions { fn default() -> Self { Self::at(0., 0., ButtonsPosition::Above) } }
impl Positions {
    pub fn at(x: f64, y: f64, buttons: ButtonsPosition) -> Self {
        Self { classes: Class::ALL.iter().map(|c| (c.name().into(), Place { position: Point { x, y }, buttons })).collect() }
    }
    pub fn get(&self, class: Class) -> Place { self.classes.get(class.name()).copied().unwrap_or_default() }
    pub fn entry(&mut self, class: Class) -> &mut Place { self.classes.entry(class.name().into()).or_default() }
    pub fn set_all(&mut self, position: Point) {
        for class in Class::ALL { self.entry(*class).position = position; }
    }
}

/// What every TCC window saves (`WindowSettingsBase`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct WindowBase {
    pub enabled: bool,
    #[serde(rename = "HideIngameUI")]
    pub hide_ingame_ui: bool,
    pub visible: bool,
    pub show_always: bool,
    pub allow_off_screen: bool,
    pub auto_dim: bool,
    pub dim_opacity: f64,
    pub max_opacity: f64,
    pub scale: f64,
    pub w: f64,
    pub h: f64,
    pub click_thru_mode: ClickThruMode,
    pub buttons_position: ButtonsPosition,
    pub positions: Positions,
    // Fixed per window, never saved.
    #[serde(skip)] pub ignore_size: bool,
    #[serde(skip)] pub undim_on_flying_guardian: bool,
    #[serde(skip)] pub per_class_position: bool,
}
impl Default for WindowBase {
    fn default() -> Self {
        Self { enabled: false, hide_ingame_ui: true, visible: false, show_always: false, allow_off_screen: false,
            auto_dim: false, dim_opacity: 0., max_opacity: 1., scale: 0., w: 0., h: 0.,
            click_thru_mode: ClickThruMode::Never, buttons_position: ButtonsPosition::Above, positions: Positions::default(),
            ignore_size: true, undim_on_flying_guardian: true, per_class_position: true }
    }
}
impl WindowBase {
    /// The usual window: on, visible, full size, half see-through out of combat.
    fn widget(x: f64, y: f64) -> Self {
        Self { enabled: true, visible: true, scale: 1., auto_dim: true, dim_opacity: 0.5,
            positions: Positions::at(x, y, ButtonsPosition::Above), undim_on_flying_guardian: false, ..Self::default() }
    }
    pub fn place(&self, class: Class) -> Place { self.positions.get(self.key(class)) }
    pub fn place_mut(&mut self, class: Class) -> &mut Place { let key = self.key(class); self.positions.entry(key) }
    /// The class whose place is used: one shared place unless the window has one per class.
    pub fn key(&self, class: Class) -> Class {
        if !self.per_class_position || class == Class::None { Class::Common } else { class }
    }
    /// "Apply current position to all classes".
    pub fn make_global(&mut self, class: Class) {
        let position = self.place(class).position;
        self.positions.set_all(position);
    }
}

/// A window's own settings next to the shared ones. `Deref`s to `WindowBase`.
macro_rules! window {
    ($(#[$meta:meta])* $name:ident { $($(#[$fmeta:meta])* $field:ident : $ty:ty = $value:expr),* $(,)? } base $base:expr) => {
        $(#[$meta])*
        #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
        #[serde(rename_all = "PascalCase", default)]
        pub struct $name {
            #[serde(flatten)] pub base: WindowBase,
            $($(#[$fmeta])* pub $field: $ty),*
        }
        impl Default for $name { fn default() -> Self { Self { base: $base, $($field: $value),* } } }
        impl std::ops::Deref for $name { type Target = WindowBase; fn deref(&self) -> &WindowBase { &self.base } }
        impl std::ops::DerefMut for $name { fn deref_mut(&mut self) -> &mut WindowBase { &mut self.base } }
    };
}
/// Lists of effect ids per class, keyed by class name as TCC saves them.
pub type ClassLists = BTreeMap<String, Vec<u32>>;

window!(BuffWindow { show_all: bool = true, direction: FlowDirection = FlowDirection::RightToLeft, overlap: f64 = 0.,
    // Kept only to read files from older TCC versions.
    my_abnormals: ClassLists = ClassLists::new(), specials: Vec<u32> = vec![], hidden: Vec<u32> = vec![],
} base WindowBase::widget(1., 0.7));
window!(CharacterWindow { compact_mode: bool = true, sorcerer_show_elements: bool = false, warrior_show_edge: bool = false,
    show_stamina: bool = false, custom_laurel: CustomLaurel = CustomLaurel::Game,
} base WindowBase::widget(0.4, 1.));
window!(ClassWindow { warrior_show_edge: bool = true, warrior_show_infuriate: bool = false, valkyrie_show_ragnarok: bool = false,
    valkyrie_show_godsfall: bool = false, sorcerer_show_elements: bool = true, warrior_show_traverse_cut: bool = true,
    flash_available_skills: bool = true, warrior_edge_mode: WarriorEdgeMode = WarriorEdgeMode::Rhomb,
} base WindowBase::widget(0.25, 0.6));
window!(CooldownWindow { show_items: bool = true, mode: CooldownBarMode = CooldownBarMode::Fixed,
} base WindowBase::widget(0.4, 0.7));
window!(FlightWindow { flip: bool = false, rotation: f64 = 0.,
} base WindowBase { auto_dim: false, dim_opacity: 1., per_class_position: false, undim_on_flying_guardian: true, ..WindowBase::widget(0.5, 0.5) });
window!(FloatingButtonWindow { show_notification_bubble: bool = true,
} base WindowBase { auto_dim: false, dim_opacity: 1., allow_off_screen: true, per_class_position: false, undim_on_flying_guardian: true, ..WindowBase::widget(0., 0.) });
window!(GroupWindow { hp_label_mode: GroupHpLabelMode = GroupHpLabelMode::Percentage, ignore_me: bool = false,
    hide_buffs_threshold: u32 = 7, hide_debuffs_threshold: u32 = 7, hide_hp_threshold: u32 = 7, hide_mp_threshold: u32 = 7,
    hide_st_threshold: u32 = 0, disable_abnormalities_threshold: u32 = 7, disable_abnormalities_animation_threshold: u32 = 0,
    group_size_threshold: u32 = 7, layout: GroupWindowLayout = GroupWindowLayout::RoleSeparated, show_awaken_icon: bool = true,
    show_details: bool = true, show_laurels: bool = false, show_only_aggro_stacks: bool = true,
    show_all_abnormalities: bool = false, group_abnormals: ClassLists = ClassLists::new(), hidden: Vec<u32> = vec![],
} base WindowBase { ignore_size: false, ..WindowBase::widget(0., 0.) });
// The unused civil unrest window: always off in the original too.
window!(CivilUnrestWindow {} base WindowBase { enabled: false, ..WindowBase::widget(1., 0.45) });
window!(LfgWindow { min_level: i32 = 60, max_level: i32 = 70, hide_trade_listings: bool = true,
    auto_publicize_cooldown: i32 = LfgWindow::MIN_AUTO_PUBLICIZE, blacklisted_words: Vec<String> = vec![],
} base WindowBase::default());
impl LfgWindow {
    pub const MIN_AUTO_PUBLICIZE: i32 = 20;
    pub fn set_min_level(&mut self, value: i32) {
        self.min_level = value.clamp(1, 70);
        self.max_level = self.max_level.max(self.min_level);
    }
    pub fn set_max_level(&mut self, value: i32) {
        self.max_level = value.clamp(1, 70);
        self.min_level = self.min_level.min(self.max_level);
    }
    pub fn set_auto_publicize(&mut self, value: i32) { self.auto_publicize_cooldown = value.max(Self::MIN_AUTO_PUBLICIZE); }
}
window!(LootWindow { autoroll_delay_sec: i32 = 10, roll_hot_key: HotKey = HotKey::new(vk::PAGE_UP, 0),
    pass_hot_key: HotKey = HotKey::new(vk::PAGE_DOWN, 0), toggle_hotkey: HotKey = HotKey::new(b'L' as u32, HotKey::CONTROL),
    always_roll: bool = false, always_pass: bool = false, auto_show_upon_roll: bool = true,
    auto_roll_items_blacklist_mode: bool = false, auto_pass_items_blacklist_mode: bool = false,
    auto_roll_items: Vec<u32> = vec![], auto_pass_items: Vec<u32> = vec![],
} base WindowBase { enabled: true, auto_dim: true, show_always: true, ignore_size: false, per_class_position: false, ..WindowBase::default() });
impl LootWindow {
    pub fn set_roll_hotkey(&mut self, key: HotKey) {
        self.roll_hot_key = key;
        if self.pass_hot_key == key { self.pass_hot_key = HotKey::NONE; }
    }
    pub fn set_pass_hotkey(&mut self, key: HotKey) {
        self.pass_hot_key = key;
        if self.roll_hot_key == key { self.roll_hot_key = HotKey::NONE; }
    }
    pub fn set_always_roll(&mut self, on: bool) { self.always_roll = on; if on { self.always_pass = false; } }
    pub fn set_always_pass(&mut self, on: bool) { self.always_pass = on; if on { self.always_roll = false; } }
}
window!(NotificationArea { max_notifications: i32 = 5, default_notification_duration: i32 = 5,
} base WindowBase { auto_dim: false, dim_opacity: 1., show_always: true, per_class_position: false, undim_on_flying_guardian: true, ..WindowBase::widget(0., 0.5) });
window!(NpcWindow { hide_adds: bool = false, accurate_hp: bool = true, enrage_label_mode: EnrageLabelMode = EnrageLabelMode::Remaining,
} base WindowBase::widget(0.4, 0.));
window!(PerfMonitorWindow {} base WindowBase { visible: false, auto_dim: false, dim_opacity: 1., show_always: true, per_class_position: false, ..WindowBase::widget(1., 0.45) });
window!(ChatWindow { hide_timeout: i32 = 0, background_opacity: f64 = 0.3, frame_opacity: f64 = 1., fade_out: bool = true,
    lfg_on: bool = true, can_collapse: bool = true, stays_collapsed: bool = false, show_important: bool = true,
    collapsed_height: i32 = 64, tabs: Vec<TabInfo> = vec![],
} base WindowBase { per_class_position: false, ignore_size: false, ..WindowBase::default() });

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct TabInfo {
    #[serde(alias = "TabName")] pub name: String,
    #[serde(alias = "Authors")] pub showed_authors: Vec<String>,
    #[serde(alias = "ExcludedAuthors")] pub hidden_authors: Vec<String>,
    pub showed_keywords: Vec<String>,
    pub hidden_keywords: Vec<String>,
    #[serde(alias = "Channels")] pub showed_channels: Vec<ChatChannel>,
    #[serde(alias = "ExcludedChannels")] pub hidden_channels: Vec<ChatChannel>,
}

/// Windows key codes, as .NET saves them.
pub mod vk {
    pub const PAGE_UP: u32 = 33;
    pub const PAGE_DOWN: u32 = 34;
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct HotKey { pub key: u32, pub modifier: u32 }
impl Default for HotKey { fn default() -> Self { Self::NONE } }
impl HotKey {
    pub const ALT: u32 = 1;
    pub const CONTROL: u32 = 2;
    pub const SHIFT: u32 = 4;
    pub const NONE: HotKey = HotKey { key: 0, modifier: 0 };
    pub const fn new(key: u32, modifier: u32) -> Self { Self { key, modifier } }
}
impl std::fmt::Display for HotKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        for (bit, name) in [(Self::CONTROL, "Ctrl"), (Self::SHIFT, "Shift"), (Self::ALT, "Alt")] {
            if self.modifier & bit != 0 { write!(f, "{name} + ")?; }
        }
        write!(f, "{}", key_name(self.key))
    }
}
/// The name .NET shows for a key code.
pub fn key_name(key: u32) -> String {
    match key {
        0 => "None".into(),
        8 => "Back".into(), 9 => "Tab".into(), 13 => "Return".into(), 19 => "Pause".into(), 20 => "Capital".into(), 27 => "Escape".into(), 32 => "Space".into(),
        33 => "PageUp".into(), 34 => "Next".into(), 35 => "End".into(), 36 => "Home".into(),
        37 => "Left".into(), 38 => "Up".into(), 39 => "Right".into(), 40 => "Down".into(),
        44 => "PrintScreen".into(), 45 => "Insert".into(), 46 => "Delete".into(),
        48..=57 => format!("D{}", key - 48),
        65..=90 => char::from(key as u8).to_string(),
        96..=105 => format!("NumPad{}", key - 96),
        106 => "Multiply".into(), 107 => "Add".into(), 109 => "Subtract".into(), 110 => "Decimal".into(), 111 => "Divide".into(),
        112..=135 => format!("F{}", key - 111),
        144 => "NumLock".into(), 145 => "Scroll".into(),
        186 => "Oem1".into(), 187 => "Oemplus".into(), 188 => "Oemcomma".into(), 189 => "OemMinus".into(), 190 => "OemPeriod".into(),
        191 => "Oem2".into(), 192 => "Oemtilde".into(), 219 => "OemOpenBrackets".into(), 220 => "Oem5".into(), 221 => "Oem6".into(), 222 => "Oem7".into(),
        226 => "OemBackslash".into(),
        other => format!("{other}"),
    }
}

/// Which effects to show, one list for every class plus one per class.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct AbnormalityLists { pub collapsible: Vec<u32>, pub show_all: bool, pub whitelist: ClassLists }
impl Default for AbnormalityLists {
    fn default() -> Self {
        Self { collapsible: vec![], show_all: false, whitelist: Class::ALL.iter().map(|c| (c.name().into(), vec![])).collect() }
    }
}
impl AbnormalityLists {
    pub fn can_collapse(&self, id: u32) -> bool { self.collapsible.contains(&id) }
    pub fn can_show(&self, id: u32, me: Class) -> bool {
        self.show_all || self.list(Class::Common).contains(&id) || self.list(me).contains(&id)
    }
    pub fn list(&self, class: Class) -> &[u32] { self.whitelist.get(class.name()).map_or(&[], Vec::as_slice) }
    pub fn list_mut(&mut self, class: Class) -> &mut Vec<u32> { self.whitelist.entry(class.name().into()).or_default() }
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct AbnormalitySettings {
    pub favorites: Vec<u32>,
    #[serde(rename = "Self")] pub own: AbnormalityLists,
    pub group: AbnormalityLists,
}
impl AbnormalitySettings { pub fn is_favorite(&self, id: u32) -> bool { self.favorites.contains(&id) } }
impl Default for AbnormalitySettings {
    fn default() -> Self {
        let mut own = AbnormalityLists::default();
        let lists: &[(Class, &[u32])] = &[
            (Class::Warrior, &[100800, 100801]),
            (Class::Lancer, &[200230, 200231, 200232, 201701]),
            (Class::Slayer, &[300800, 300801, 300805]),
            (Class::Berserker, &[401705, 401706, 401710, 400500, 400501, 400508, 400710, 400711]),
            (Class::Sorcerer, &[21170, 22120, 23180, 26250, 29011, 25170, 25171, 25201, 25202, 500100, 500150, 501600, 501650, 502001, 502051, 502070, 502071, 502072]),
            (Class::Archer, &[601400, 601450, 601460, 88608101, 88608102, 88608103, 88608104, 88608105, 88608106, 88608107, 88608108, 88608109, 88608110, 602101, 602102, 602103, 601611]),
            (Class::Reaper, &[10151010, 10151131, 10151192]),
            (Class::Gunner, &[89105101, 89105102, 89105103, 89105104, 89105105, 89105106, 89105107, 89105108, 89105109, 89105110, 89105111, 89105112, 89105113, 89105114, 89105115, 89105116, 89105117, 89105118, 89105119, 89105120, 10152340, 10152351]),
            (Class::Brawler, &[31020, 10153210]),
            (Class::Ninja, &[89314201, 89314202, 89314203, 89314204, 89314205, 89314206, 89314207, 89314208, 89314209, 89314210, 89314211, 89314212, 89314213, 89314214, 89314215, 89314216, 89314217, 89314218, 89314219, 89314220, 10154480, 10154450]),
            (Class::Valkyrie, &[10155130, 10155551, 10155510, 10155512, 10155540, 10155541, 10155542]),
            (Class::Common, &[6001, 6002, 6003, 6004, 6012, 6013, 702004, 805800, 805803, 200700, 200701, 200731, 800300, 800301, 800302, 800303, 800304, 702001]),
        ];
        for (class, ids) in lists { *own.list_mut(*class) = ids.to_vec(); }
        Self { favorites: vec![], own, group: AbnormalityLists::default() }
    }
}

macro_rules! settings {
    ($($(#[$fmeta:meta])* $field:ident : $ty:ty = $value:expr),* $(,)?) => {
        /// Everything TCC saves (`SettingsContainer`).
        #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
        #[serde(rename_all = "PascalCase", default)]
        pub struct Settings { $($(#[$fmeta])* pub $field: $ty),* }
        impl Default for Settings { fn default() -> Self { Self { $($field: $value),* } } }
    };
}
const CTRL: u32 = HotKey::CONTROL;
const CTRL_ALT: u32 = HotKey::CONTROL | HotKey::ALT;
settings! {
    last_language: String = String::new(),
    language_override: LanguageOverride = LanguageOverride::None,
    show_trade_lfg: bool = true,
    use_hotkeys: bool = true,
    ethical_mode: bool = false,
    hide_handles: bool = false,
    high_priority: bool = false,
    force_software_rendering: bool = true,
    show_ingame_chat: bool = false,
    check_opcodes_hash: bool = true,
    check_guild_bam_without_opcode: bool = false,
    beta_notification: bool = true,
    fps_at_guardian: bool = true,
    integrated_gpu_sleep_workaround: bool = false,
    enable_proxy: bool = true,
    #[serde(rename = "DontShowFUBH")] dont_show_fubh: bool = false,
    abnormality_shape: ControlShape = ControlShape::Round,
    skill_shape: ControlShape = ControlShape::Round,
    capture_mode: CaptureMode = CaptureMode::Npcap,
    mention_mode: MentionMode = MentionMode::All,
    lfg_hotkey: HotKey = HotKey::new(b'Y' as u32, CTRL),
    dashboard_hotkey: HotKey = HotKey::new(b'I' as u32, CTRL),
    settings_hotkey: HotKey = HotKey::new(b'O' as u32, CTRL),
    skill_settings_hotkey: HotKey = HotKey::new(b'K' as u32, CTRL),
    abnormal_settings_hotkey: HotKey = HotKey::new(b'B' as u32, CTRL),
    force_clickable_chat_hotkey: HotKey = HotKey::new(b'C' as u32, CTRL_ALT),
    return_to_lobby_hotkey: HotKey = HotKey::new(b'R' as u32, CTRL_ALT),
    toggle_boundaries_hotkey: HotKey = HotKey::new(b'H' as u32, CTRL_ALT),
    toggle_hide_all_hotkey: HotKey = HotKey::new(b'Z' as u32, CTRL_ALT),
    webhook_enabled_field_boss: bool = false,
    webhook_url_field_boss: String = String::new(),
    webhook_message_field_boss_spawn: String = "@here {bossName} spawned in {regionName}!".into(),
    webhook_message_field_boss_die: String = "{bossName} is dead.".into(),
    webhook_enabled_guild_bam: bool = false,
    webhook_url_guild_bam: String = String::new(),
    webhook_message_guild_bam: String = "@here Guild BAM will spawn soon!".into(),
    webhook_enabled_mentions: bool = false,
    webhook_url_mentions: String = String::new(),
    cooldown_window_settings: CooldownWindow = CooldownWindow::default(),
    character_window_settings: CharacterWindow = CharacterWindow::default(),
    npc_window_settings: NpcWindow = NpcWindow::default(),
    buff_window_settings: BuffWindow = BuffWindow::default(),
    class_window_settings: ClassWindow = ClassWindow::default(),
    group_window_settings: GroupWindow = GroupWindow::default(),
    flight_gauge_window_settings: FlightWindow = FlightWindow::default(),
    floating_button_settings: FloatingButtonWindow = FloatingButtonWindow::default(),
    civil_unrest_window_settings: CivilUnrestWindow = CivilUnrestWindow::default(),
    lfg_window_settings: LfgWindow = LfgWindow::default(),
    notification_area_settings: NotificationArea = NotificationArea::default(),
    perf_monitor_settings: PerfMonitorWindow = PerfMonitorWindow::default(),
    loot_distribution_window_settings: LootWindow = LootWindow::default(),
    chat_windows_settings: Vec<ChatWindow> = vec![],
    chat_enabled: bool = false,
    disable_lfg_chat_messages: bool = true,
    show_channel: bool = true,
    show_timestamp: bool = true,
    chat_timestamp_seconds: bool = false,
    animate_chat_messages: bool = false,
    max_messages: i32 = 500,
    spam_threshold: i32 = 2,
    font_size: i32 = 15,
    chat_scroll_amount: i32 = 1,
    user_excluded_sys_msg: Vec<String> = vec![],
    translation_mode: TranslationMode = TranslationMode::MergedTranslationFirst,
    last_account_name_hash: String = String::new(),
    background_notifications: bool = false,
    enable_player_menu: bool = false,
    cooldowns_decimal_mode: CooldownDecimalMode = CooldownDecimalMode::LessThanTen,
    abnormality_settings: AbnormalitySettings = AbnormalitySettings::default(),
    // Reading old files: set once the lists of older versions were moved over.
    stat_sent_version: String = String::new(),
}

pub const FILE: &str = "tcc-settings.json";
/// Written into `StatSentVersion`; a file without it comes from an older TCC.
pub const VERSION: &str = "TCC v1.4.166";

impl Settings {
    /// The language of names and texts: the chosen one, or the one of the last game.
    pub fn language(&self) -> &str {
        match self.language_override { LanguageOverride::None => &self.last_language, chosen => chosen.label() }
    }
    pub fn chat_enabled(&self) -> bool { self.chat_windows_settings.first().map_or(self.chat_enabled, |chat| chat.enabled) }
    pub fn set_chat_enabled(&mut self, on: bool) {
        self.chat_enabled = on;
        for chat in &mut self.chat_windows_settings {
            chat.enabled = on;
            if on { chat.visible = true; }
        }
    }
    /// `RegionOverride`: without one, names are in English until the next login says otherwise.
    pub fn set_language_override(&mut self, region: LanguageOverride) {
        if self.language_override == region { return; }
        self.language_override = region;
        if region == LanguageOverride::None { self.last_language = "EU-EN".into(); }
    }
    /// 0 means as many as there are.
    pub fn set_max_messages(&mut self, value: i32) { self.max_messages = if value <= 0 { i32::MAX } else { value }; }
    /// Read a settings file. What it lacks, or holds in a way that makes no sense, keeps its default.
    pub fn load(path: &Path) -> Result<Self> {
        let text = std::fs::read_to_string(path).with_context(|| format!("Reading {}", path.display()))?;
        Self::parse(&text).with_context(|| format!("Reading {}", path.display()))
    }
    pub fn parse(text: &str) -> Result<Self> {
        let saved: Value = serde_json::from_str(text.trim_start_matches('\u{feff}'))?;
        let saved = saved.as_object().context("Expected a settings object")?;
        let mut merged = serde_json::to_value(Self::default())?;
        for (key, value) in saved {
            let before = merged.get(key).cloned();
            merge(&mut merged[key.as_str()], value);
            // One broken entry must not lose the rest of the file.
            if serde_json::from_value::<Settings>(merged.clone()).is_err() {
                match before { Some(before) => merged[key.as_str()] = before, None => { merged.as_object_mut().unwrap().remove(key); } }
            }
        }
        let mut settings: Settings = serde_json::from_value(merged)?;
        settings.fixed_values();
        if settings.stat_sent_version != VERSION { settings.adopt_old_lists(); }
        Ok(settings)
    }
    /// The parts of a window that are not saved come from the window itself.
    fn fixed_values(&mut self) {
        let fresh = Settings::default();
        macro_rules! fix { ($($field:ident),*) => { $(self.$field.base.take_fixed(&fresh.$field.base);)* } }
        fix!(cooldown_window_settings, character_window_settings, npc_window_settings, buff_window_settings, class_window_settings,
            group_window_settings, flight_gauge_window_settings, floating_button_settings, civil_unrest_window_settings,
            lfg_window_settings, notification_area_settings, perf_monitor_settings, loot_distribution_window_settings);
        let chat = ChatWindow::default();
        for window in &mut self.chat_windows_settings { window.base.take_fixed(&chat.base); }
        self.civil_unrest_window_settings.enabled = false;
        self.perf_monitor_settings.enabled = true;
        self.enable_proxy = true;
    }
    /// Older versions kept the effect lists inside the window settings.
    fn adopt_old_lists(&mut self) {
        let buffs = &mut self.buff_window_settings;
        self.abnormality_settings.favorites.append(&mut buffs.specials);
        self.abnormality_settings.own.collapsible.append(&mut buffs.hidden);
        self.abnormality_settings.own.show_all = buffs.show_all;
        for (class, ids) in std::mem::take(&mut buffs.my_abnormals) { self.abnormality_settings.own.whitelist.insert(class, ids); }
        let group = &mut self.group_window_settings;
        self.abnormality_settings.group.collapsible.append(&mut group.hidden);
        self.abnormality_settings.group.show_all = group.show_all_abnormalities;
        for (class, ids) in std::mem::take(&mut group.group_abnormals) { self.abnormality_settings.group.whitelist.insert(class, ids); }
        self.stat_sent_version = VERSION.into();
    }
    pub fn save(&self, path: &Path) -> Result<()> {
        let mut copy = self.clone();
        copy.chat_windows_settings.retain(|window| !window.tabs.is_empty());
        copy.stat_sent_version = VERSION.into();
        let text = serde_json::to_string_pretty(&copy)?;
        crate::files::write(path, text.as_bytes())
    }
}
impl WindowBase {
    fn take_fixed(&mut self, from: &WindowBase) {
        self.ignore_size = from.ignore_size;
        self.undim_on_flying_guardian = from.undim_on_flying_guardian;
        self.per_class_position = from.per_class_position;
    }
}
fn merge(target: &mut Value, saved: &Value) {
    match (target, saved) {
        (Value::Object(target), Value::Object(saved)) => {
            for (key, value) in saved { merge(target.entry(key.clone()).or_insert(Value::Null), value); }
        }
        (_, Value::Null) => {}
        (target, saved) => *target = saved.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_saved_file_reads_back_the_same() {
        let mut settings = Settings { stat_sent_version: VERSION.into(), ..Settings::default() };
        settings.cooldown_window_settings.place_mut(Class::Lancer).position = Point { x: 0.25, y: 0.125 };
        settings.chat_windows_settings.push(ChatWindow { tabs: vec![TabInfo { name: "ALL".into(), ..TabInfo::default() }], ..ChatWindow::default() });
        let text = serde_json::to_string_pretty(&settings).unwrap();
        assert!(text.contains("\"0.25,0.125\""));
        assert!(text.contains("\"HideIngameUI\": true"));
        assert_eq!(Settings::parse(&text).unwrap(), settings);
    }
    #[test]
    fn a_short_or_partly_broken_file_keeps_the_defaults_of_each_window() {
        let settings = Settings::parse(r#"{"UseHotkeys":false,"SkillShape":99,"NpcWindowSettings":{"Scale":1.5},"LfgHotkey":{"Key":85,"Modifier":3}}"#).unwrap();
        assert!(!settings.use_hotkeys);
        assert_eq!(settings.skill_shape, ControlShape::Round);
        assert_eq!(settings.npc_window_settings.scale, 1.5);
        assert_eq!(settings.npc_window_settings.place(Class::Archer).position, Point { x: 0.4, y: 0. });
        assert!(settings.npc_window_settings.auto_dim);
        assert_eq!(settings.lfg_hotkey.to_string(), "Ctrl + Alt + U");
    }
    #[test]
    fn lists_of_older_versions_move_to_their_new_place() {
        let settings = Settings::parse(r#"{"StatSentVersion":"TCC v1.4.100","BuffWindowSettings":{"Specials":[5],"Hidden":[6],"ShowAll":false,"MyAbnormals":{"Archer":[7]}}}"#).unwrap();
        assert_eq!(settings.abnormality_settings.favorites, [5]);
        assert_eq!(settings.abnormality_settings.own.collapsible, [6]);
        assert!(settings.abnormality_settings.own.can_show(7, Class::Archer));
        assert!(!settings.abnormality_settings.own.can_show(7, Class::Priest));
    }
}
