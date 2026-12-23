use crate::combat::Options;
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, path::Path};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub combat: Options,
    pub scale: f32,
    pub updates_per_second: u32,
    pub topmost: bool,
    pub click_through: bool,
    pub shown_players: usize,
    pub language: String,
    pub show_crit_damage: bool,
    pub show_heal_crit: bool,
    pub detect_bosses_by_gauge: bool,
    pub appearance: crate::presentation::Appearance,
    pub hotkeys: crate::hotkeys::Hotkeys,
    pub advanced: crate::preferences::Advanced,
    /// Retained configuration values have no side effects; no updater exists.
    pub legacy: BTreeMap<String, String>,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            combat: Options::default(),
            scale: 1.0,
            updates_per_second: 1,
            topmost: true,
            click_through: false,
            shown_players: 5,
            language: "Auto".into(),
            show_crit_damage: false,
            show_heal_crit: true,
            detect_bosses_by_gauge: false,
            appearance: Default::default(),
            hotkeys: Default::default(),
            advanced: Default::default(),
            legacy: BTreeMap::new(),
        }
    }
}
impl Settings {
    pub fn upgrade_missing_sections(
        mut current: serde_json::Value,
        original: &Self,
    ) -> Result<Self> {
        let baseline = serde_json::to_value(original)?;
        let object = current
            .as_object_mut()
            .context("Expected native meter settings object")?;
        for key in ["advanced", "hotkeys"] {
            if !object.contains_key(key) {
                object.insert(key.into(), baseline[key].clone());
            }
        }
        let result: Self = serde_json::from_value(current)?;
        result.validate()?;
        Ok(result)
    }
    pub fn validate(&self) -> Result<()> {
        anyhow::ensure!(
            self.scale.is_finite() && self.scale > 0. && self.scale <= 10.,
            "Invalid meter scale"
        );
        anyhow::ensure!(
            (1..=60).contains(&self.updates_per_second),
            "Invalid meter refresh rate"
        );
        anyhow::ensure!(self.shown_players <= 1000, "Invalid displayed player count");
        let appearance = &self.appearance;
        anyhow::ensure!(
            (1..=60).contains(&self.advanced.graph.cma_seconds)
                && self.advanced.graph.displayed_interval <= 86400,
            "Invalid graph interval"
        );
        for status in [
            &self.advanced.boss_gauge,
            &self.advanced.debuffs,
            &self.advanced.history,
            &self.advanced.popup_notification,
        ] {
            anyhow::ensure!(
                status.x.is_finite()
                    && status.y.is_finite()
                    && status.scale.is_finite()
                    && status.scale > 0.
                    && status.scale <= 10.,
                "Invalid secondary window geometry"
            );
        }
        anyhow::ensure!(
            appearance.x.is_finite() && appearance.y.is_finite(),
            "Invalid meter location"
        );
        anyhow::ensure!(
            appearance.width.is_finite() && (265.0..=10000.0).contains(&appearance.width),
            "Invalid meter width"
        );
        anyhow::ensure!(
            (0.0..=1.0).contains(&appearance.main_opacity)
                && (0.0..=1.0).contains(&appearance.detail_opacity)
                && (0.0..=1.0).contains(&self.advanced.popup_transparency),
            "Invalid meter opacity"
        );
        Ok(())
    }
    pub fn import_window_xml(text: &str) -> Result<Self> {
        let xml = roxmltree::Document::parse(text).context("Invalid Shinra window.xml")?;
        let root = xml.root_element();
        anyhow::ensure!(
            root.tag_name().name() == "window",
            "Expected a Shinra window settings document"
        );
        let mut result = Self::default();
        result.advanced = crate::preferences::Advanced::import_xml(root)?;
        for node in root
            .children()
            .filter(|node| node.is_element() && !node.children().any(|child| child.is_element()))
        {
            let name = node.tag_name().name();
            let value = node.text().unwrap_or("").trim();
            if name != "autoupdate" {
                result.legacy.insert(name.into(), value.into());
            }
            let boolean = || -> Result<bool> {
                match value.to_ascii_lowercase().as_str() {
                    "true" => Ok(true),
                    "false" => Ok(false),
                    _ => anyhow::bail!("Invalid {name} boolean"),
                }
            };
            match name {
                "partyonly" => result.combat.party_only = boolean()?,
                "only_bosses" => result.combat.bosses_only = boolean()?,
                "display_only_boss_hit_by_meter_user" => {
                    result.combat.boss_must_be_hit_by_me = boolean()?
                }
                "idle_reset_timeout" => result.combat.idle_reset_seconds = value.parse()?,
                "scale" => result.scale = value.parse()?,
                "updates_per_second" => result.updates_per_second = value.parse()?,
                "topmost" => result.topmost = boolean()?,
                "click_throu" => result.click_through = boolean()?,
                "number_of_players_displayed" => result.shown_players = value.parse()?,
                "language" => result.language = value.into(),
                "show_crit_damage_rate" => result.show_crit_damage = boolean()?,
                "showhealcrit" => result.show_heal_crit = boolean()?,
                "detect_bosses_only_by_hp_bar" => result.detect_bosses_by_gauge = boolean()?,
                "remove_tera_alt_enter_hotkey" => result.hotkeys.remove_alt_enter = boolean()?,
                _ => {}
            }
        }
        anyhow::ensure!(
            result.scale.is_finite() && result.scale > 0.0,
            "Invalid meter scale"
        );
        result.updates_per_second = result.updates_per_second.clamp(1, 60);
        for node in root.children().filter(|node| node.is_element()) {
            let child = |name: &str| {
                node.children()
                    .find(|child| child.has_tag_name(name))
                    .and_then(|child| child.text())
            };
            match node.tag_name().name() {
                "location" => {
                    if let Some(x) = child("x") {
                        result.appearance.x = x.parse()?;
                    }
                    if let Some(y) = child("y") {
                        result.appearance.y = y.parse()?;
                    }
                }
                "opacity" => {
                    if let Some(x) = child("mainWindow") {
                        result.appearance.main_opacity = x.parse::<f32>()? / 100.;
                    }
                    if let Some(x) = child("otherWindow") {
                        result.appearance.detail_opacity = x.parse::<f32>()? / 100.;
                    }
                }
                "metrics" => {
                    for group in node.children().filter(|node| node.is_element()) {
                        let values: Vec<_> = group
                            .children()
                            .filter(|node| node.has_tag_name("metric"))
                            .map(|node| {
                                serde_json::from_value(serde_json::Value::String(
                                    node.text().unwrap_or("None").into(),
                                ))
                            })
                            .collect::<std::result::Result<_, _>>()?;
                        let mut array = [crate::presentation::Metric::None; 5];
                        for (i, value) in values.into_iter().take(5).enumerate() {
                            array[i] = value;
                        }
                        match group.tag_name().name() {
                            "dps_metrics" => result.appearance.dps_metrics = array,
                            "tank_metrics" => result.appearance.tank_metrics = array,
                            "healer_metrics" => result.appearance.healer_metrics = array,
                            _ => {}
                        }
                    }
                }
                _ => {}
            }
        }
        result.apply_legacy_appearance()?;
        result.validate()?;
        Ok(result)
    }
    pub fn load(path: &Path) -> Result<Self> {
        let raw: serde_json::Value = serde_json::from_slice(&std::fs::read(path)?)?;
        let has_appearance = raw.get("appearance").is_some();
        let mut result: Self = serde_json::from_value(raw)?;
        if !has_appearance {
            result.apply_legacy_appearance()?;
        }
        result.validate()?;
        Ok(result)
    }
    fn apply_legacy_appearance(&mut self) -> Result<()> {
        for (key, target) in [
            ("background_color", &mut self.appearance.background),
            ("border_color", &mut self.appearance.border),
            ("stat_dps_color", &mut self.appearance.dps_color),
            ("stat_tank_color", &mut self.appearance.tank_color),
            ("stat_healer_color", &mut self.appearance.healer_color),
            ("stat_player_color", &mut self.appearance.self_color),
        ] {
            if let Some(text) = self.legacy.get(key) {
                let text = text.trim_start_matches('#');
                let color =
                    u32::from_str_radix(text, 16).with_context(|| format!("Invalid {key}"))?;
                *target = if text.len() == 6 {
                    0xff000000 | color
                } else {
                    color
                };
            }
        }
        if let Some(value) = self.legacy.get("remember_position") {
            self.appearance.remember_position = value.eq_ignore_ascii_case("true");
        }
        anyhow::ensure!(
            self.appearance.x.is_finite() && self.appearance.y.is_finite(),
            "Invalid meter location"
        );
        anyhow::ensure!(
            (0.0..=1.0).contains(&self.appearance.main_opacity)
                && (0.0..=1.0).contains(&self.appearance.detail_opacity),
            "Invalid meter opacity"
        );
        Ok(())
    }
}
