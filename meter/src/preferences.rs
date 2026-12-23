//! Remaining original display, export and notification preferences.
use serde::{Deserialize, Serialize};
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Server {
    pub upload_url: String,
    pub allowed_area_url: String,
    pub glyph_url: String,
    pub username: String,
    pub token: String,
    pub enabled: bool,
    /// Only its name shows on the settings page.
    pub minimized: bool,
}
impl std::fmt::Debug for Server {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Server")
            .field("upload_url", &self.upload_url)
            .field("enabled", &self.enabled)
            .finish_non_exhaustive()
    }
}
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub enum GraphMode {
    #[default]
    CMA,
    DPS,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct GraphOptions {
    pub enabled: bool,
    pub animated: bool,
    pub displayed_interval: usize,
    pub cma_seconds: u32,
    pub mode: GraphMode,
}
impl Default for GraphOptions {
    fn default() -> Self {
        Self {
            enabled: false,
            animated: false,
            displayed_interval: 120,
            cma_seconds: 10,
            mode: GraphMode::CMA,
        }
    }
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WindowStatus {
    pub x: f64,
    pub y: f64,
    pub visible: bool,
    pub scale: f32,
}
impl Default for WindowStatus {
    fn default() -> Self {
        Self {
            x: 0.,
            y: 0.,
            visible: false,
            scale: 1.,
        }
    }
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Advanced {
    pub servers: Vec<Server>,
    pub chat_colors: std::collections::BTreeMap<String, u32>,
    pub allow_transparency: bool,
    pub invisible_when_no_stats: bool,
    pub always_visible: bool,
    pub snap_to_borders: bool,
    pub self_on_top: bool,
    pub low_priority: bool,
    pub aggro_timer: bool,
    pub show_time_left: bool,
    pub ignore_packets_threshold: bool,
    pub boss_gauge: WindowStatus,
    pub debuffs: WindowStatus,
    pub history: WindowStatus,
    pub popup_notification: WindowStatus,
    /// How see-through the background of the alert notifications is, from 0 to 1.
    pub popup_transparency: f32,
    pub popup_click_through: bool,
    pub no_abnormals_in_hud: bool,
    pub graph: GraphOptions,
    pub ui_language: String,
    pub tts_max_size: usize,
    pub tts_truncate: bool,
    pub notifications: bool,
    pub auto_disable_chat_when_overloaded: bool,
    pub mute_sound: bool,
    pub copy_inspect: bool,
    pub disable_party_event: bool,
    pub show_afk_events_ingame: bool,
    pub export_excel: bool,
    pub export_json: bool,
    pub export_packet_logs: bool,
    pub export_directory: String,
    pub export_path_template: String,
    pub excel_cma_seconds: u32,
    pub no_paste: bool,
    pub format_paste: bool,
    pub paste_delay_ms: u64,
    pub rich_presence: bool,
    pub rich_location: bool,
    pub rich_character: bool,
    pub rich_status: bool,
    pub rich_party: bool,
}
impl Default for Advanced {
    fn default() -> Self {
        Self {
            servers: vec![
                Server {
                    upload_url: "https://moongourd.com/api/shinra/upload".into(),
                    allowed_area_url: "https://moongourd.com/api/shinra/whitelist".into(),
                    glyph_url: "https://moongourd.com/api/shinra/upload_glyph".into(),
                    ..Default::default()
                },
                Server {
                    upload_url: "https://api.teralogs.com/v1/upload".into(),
                    allowed_area_url: "https://api.teralogs.com/v1/whitelist".into(),
                    ..Default::default()
                },
            ],
            chat_colors: [
                ("whisper", 0xffffc0cb),
                ("alliance", 0xff008000),
                ("area", 0xff800080),
                ("general", 0xffffff00),
                ("group", 0xff00ffff),
                ("guild", 0xff90ee90),
                ("raid", 0xffffa500),
                ("say", 0xffffffff),
                ("trading", 0xffa0522d),
                ("emotes", 0xffffffff),
                ("private_channel", 0xffff0000),
            ]
            .into_iter()
            .map(|(name, color)| (name.into(), color))
            .collect(),
            allow_transparency: true,
            invisible_when_no_stats: false,
            always_visible: false,
            snap_to_borders: true,
            self_on_top: false,
            low_priority: true,
            aggro_timer: true,
            show_time_left: false,
            ignore_packets_threshold: false,
            boss_gauge: WindowStatus {
                visible: true,
                ..Default::default()
            },
            debuffs: Default::default(),
            history: Default::default(),
            popup_notification: WindowStatus {
                x: 30.,
                y: 90.,
                visible: true,
                scale: 1.,
            },
            popup_transparency: 0.15,
            popup_click_through: false,
            no_abnormals_in_hud: false,
            graph: Default::default(),
            ui_language: "Auto".into(),
            tts_max_size: 40,
            tts_truncate: true,
            notifications: true,
            auto_disable_chat_when_overloaded: false,
            mute_sound: false,
            copy_inspect: true,
            disable_party_event: false,
            show_afk_events_ingame: false,
            export_excel: false,
            export_json: false,
            export_packet_logs: false,
            export_directory: String::new(),
            export_path_template: "{Area}/{Boss} {Date} {Time} {User}".into(),
            excel_cma_seconds: 1,
            no_paste: false,
            format_paste: true,
            paste_delay_ms: 150,
            rich_presence: true,
            rich_location: true,
            rich_character: false,
            rich_status: true,
            rich_party: true,
        }
    }
}
impl Advanced {
    pub fn import_xml(root: roxmltree::Node<'_, '_>) -> anyhow::Result<Self> {
        let mut value = Self::default();
        for node in root.children().filter(|node| node.is_element()) {
            let text = node.text().unwrap_or("").trim();
            let boolean = text.eq_ignore_ascii_case("true");
            match node.tag_name().name() {
                name if name.ends_with("_color") => {
                    if let Some(key) = name.strip_suffix("_color") {
                        if value.chat_colors.contains_key(key) {
                            let text = text.trim_start_matches('#');
                            if let Ok(color) = u32::from_str_radix(text, 16) {
                                value.chat_colors.insert(
                                    key.into(),
                                    if text.len() == 6 {
                                        0xff000000 | color
                                    } else {
                                        color
                                    },
                                );
                            }
                        }
                    }
                }
                "dps_servers" => {
                    value.servers.clear();
                    for server in node.children().filter(|node| node.has_tag_name("server")) {
                        let get = |name: &str| {
                            server
                                .children()
                                .find(|child| child.has_tag_name(name))
                                .and_then(|child| child.text())
                                .unwrap_or("")
                                .to_owned()
                        };
                        value.servers.push(Server {
                            upload_url: get("upload_url"),
                            allowed_area_url: get("allowed_area_url"),
                            glyph_url: get("glyph_url"),
                            username: get("username"),
                            token: get("token"),
                            enabled: server
                                .attribute("enabled")
                                .is_some_and(|text| text.eq_ignore_ascii_case("true"))
                                || get("enabled").eq_ignore_ascii_case("true"),
                            minimized: false,
                        });
                    }
                }
                "allow_transparency" => value.allow_transparency = boolean,
                "invisible_ui_when_no_stats" => value.invisible_when_no_stats = boolean,
                "always_visible" => value.always_visible = boolean,
                "snapToBorders" => value.snap_to_borders = boolean,
                "meter_user_on_top" => value.self_on_top = boolean,
                "low_priority" => value.low_priority = boolean,
                "display_timer_based_on_aggro" => value.aggro_timer = boolean,
                "showtimeleft" => value.show_time_left = boolean,
                "ignore_packets_threshold" => value.ignore_packets_threshold = boolean,
                "no_abnormals_in_hud" => value.no_abnormals_in_hud = boolean,
                "uilanguage" | "ui_language" => value.ui_language = text.into(),
                "max_tts_size" => value.tts_max_size = text.parse()?,
                "tts_size_exceeded_truncate" => value.tts_truncate = boolean,
                "enable_chat_and_notifications" => value.notifications = boolean,
                "auto_disable_chat_when_overloaded" => {
                    value.auto_disable_chat_when_overloaded = boolean
                }
                "mute_sound" => value.mute_sound = boolean,
                "copy_inspect" => value.copy_inspect = boolean,
                "disable_party_event" => value.disable_party_event = boolean,
                "show_afk_events_ingame" => value.show_afk_events_ingame = boolean,
                "excel" => value.export_excel = boolean,
                "json" => value.export_json = boolean,
                "export_packet_logs" => value.export_packet_logs = boolean,
                "excel_save_directory" => value.export_directory = text.into(),
                "excel_path_template" => value.export_path_template = text.into(),
                "excel_cma_dps_seconds" => value.excel_cma_seconds = text.parse()?,
                "no_paste" => value.no_paste = boolean,
                "format_paste_string" => value.format_paste = boolean,
                "lf_delay" => value.paste_delay_ms = text.parse()?,
                "boss_gage_window" => value.boss_gauge = window_status(node),
                "debuff_uptime_window" => value.debuffs = window_status(node),
                "upload_history_window" => value.history = window_status(node),
                "popup_notification_location" => value.popup_notification = window_status(node),
                "realtime_graph" => {
                    for child in node.children().filter(|child| child.is_element()) {
                        let text = child.text().unwrap_or("").trim();
                        match child.tag_name().name() {
                            "enabled" => value.graph.enabled = text.eq_ignore_ascii_case("true"),
                            "animated" => value.graph.animated = text.eq_ignore_ascii_case("true"),
                            "displayed_interval" => {
                                value.graph.displayed_interval = text.parse()?
                            }
                            "cma_seconds" => value.graph.cma_seconds = text.parse()?,
                            "graph_mode" => {
                                value.graph.mode = if text == "DPS" {
                                    GraphMode::DPS
                                } else {
                                    GraphMode::CMA
                                }
                            }
                            _ => {}
                        }
                    }
                }
                "rich_presence" => {
                    for child in node.children().filter(|child| child.is_element()) {
                        let on = child
                            .text()
                            .unwrap_or("")
                            .trim()
                            .eq_ignore_ascii_case("true");
                        match child.tag_name().name() {
                            "enabled" => value.rich_presence = on,
                            "show_location" => value.rich_location = on,
                            "show_character" => value.rich_character = on,
                            "show_status" => value.rich_status = on,
                            "show_party" => value.rich_party = on,
                            _ => {}
                        }
                    }
                }
                _ => {}
            }
        }
        Ok(value)
    }
}
fn window_status(node: roxmltree::Node<'_, '_>) -> WindowStatus {
    let coordinate = |name: &str| {
        node.descendants()
            .find(|node| node.has_tag_name(name))
            .and_then(|node| node.text())
            .and_then(|text| text.parse().ok())
            .unwrap_or(0.)
    };
    WindowStatus {
        x: coordinate("x"),
        y: coordinate("y"),
        visible: node
            .attribute("visible")
            .is_some_and(|text| text.eq_ignore_ascii_case("true")),
        scale: node
            .attribute("scale")
            .and_then(|text| text.parse::<f32>().ok())
            .filter(|scale| scale.is_finite() && *scale > 0.)
            .unwrap_or(1.),
    }
}
