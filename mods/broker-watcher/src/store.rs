//! Validated settings schema, and the changes the settings page makes.

use crate::catalog::{
    default_981035_watch, is_valid_stat_name, possible_rolls, RANKS,
};
use anyhow::{ensure, Context, Result};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashSet;

pub const MIN_INTERVAL_SECONDS: u64 = 10;
pub const MAX_INTERVAL_SECONDS: u64 = 3600;
pub const DEFAULT_INTERVAL_SECONDS: u64 = 60;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EquipmentRules {
    pub support_passivity_id: u32,
    pub support_name: String,
    pub roll_count: usize,
    pub allowed_stats: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub support_passivity_ids: Option<Vec<u32>>,
}

impl EquipmentRules {
    pub fn accepted_passivities(&self) -> Vec<u32> {
        match &self.support_passivity_ids {
            Some(ids) => ids.clone(),
            None => vec![self.support_passivity_id],
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedQuery {
    pub packet: String,
    pub scope: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WatchEntry {
    pub id: u32,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rules: Option<EquipmentRules>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub query: Option<SavedQuery>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingsDoc {
    pub enabled: bool,
    pub interval_seconds: u64,
    pub watches: Vec<WatchEntry>,
}

pub fn default_settings_doc() -> SettingsDoc {
    SettingsDoc {
        enabled: true,
        interval_seconds: DEFAULT_INTERVAL_SECONDS,
        watches: vec![default_981035_watch()],
    }
}

pub fn defaults_value() -> Value {
    serde_json::to_value(default_settings_doc()).expect("broker-watcher default settings")
}

pub fn validate_rules(rule: &EquipmentRules) -> Result<()> {
    ensure!(
        rule.support_passivity_id >= 1
            && !rule.support_name.is_empty()
            && rule.roll_count == 2
            && !rule.allowed_stats.is_empty()
            && rule
                .allowed_stats
                .iter()
                .all(|name| is_valid_stat_name(name)),
        "Invalid equipment rules: a Support Option and two allowed support rolls are required."
    );
    if let Some(ids) = &rule.support_passivity_ids {
        let mut uniq = HashSet::with_capacity(ids.len());
        ensure!(
            !ids.is_empty()
                && ids.iter().all(|&id| id >= 1 && uniq.insert(id))
                && ids.contains(&rule.support_passivity_id),
            "Support Option IDs must be unique positive item-property IDs and include the primary option."
        );
    }
    Ok(())
}

pub fn validate_query_packet(packet_b64: &str) -> Result<Vec<u8>> {
    let bytes = STANDARD
        .decode(packet_b64)
        .context("Invalid base64 query packet")?;
    ensure!(
        bytes.len() >= 4
            && bytes.len() <= u16::MAX as usize
            && u16::from_le_bytes([bytes[0], bytes[1]]) as usize == bytes.len()
            && STANDARD.encode(&bytes) == packet_b64,
        "Invalid query packet framing"
    );
    Ok(bytes)
}

pub fn validate_settings_doc(doc: &SettingsDoc) -> Result<()> {
    ensure!(
        (MIN_INTERVAL_SECONDS..=MAX_INTERVAL_SECONDS).contains(&doc.interval_seconds),
        "Invalid settings. intervalSeconds must be 10–3600."
    );
    let mut ids = HashSet::with_capacity(doc.watches.len());
    for watch in &doc.watches {
        ensure!(
            watch.id >= 1 && ids.insert(watch.id) && !watch.name.trim().is_empty(),
            "Every watched item needs a unique item ID and a name."
        );
        if let Some(rules) = &watch.rules {
            validate_rules(rules)?;
        }
        if let Some(query) = &watch.query {
            validate_query_packet(&query.packet)
                .with_context(|| format!("Invalid query packet for item {}", watch.id))?;
        }
    }
    Ok(())
}

pub fn parse_settings_value(value: &Value) -> Result<SettingsDoc> {
    let doc: SettingsDoc =
        serde_json::from_value(value.clone()).context("Invalid broker-watcher settings.")?;
    validate_settings_doc(&doc)?;
    Ok(doc)
}

/// The button that takes back every pick of its row.
pub const ANY: &str = "Any";

/// The rows of buttons for one watched item.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Row {
    Option,
    Rank,
    Stat,
}

/// A change to one watched item, made on the settings page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WatchEdit {
    Remove,
    /// Pick a button of a row, or stop picking it.
    Pick(Row, String),
}

/// The names in each row that an item can have, and whether its rules accept them.
struct Picks([Vec<(&'static str, bool)>; 3]);

impl Picks {
    fn read(id: u32, rules: Option<&EquipmentRules>) -> Option<Self> {
        let (options, stats) = possible_rolls(id)?;
        let accepted = rules.map(EquipmentRules::accepted_passivities);
        let takes = |id: &u32| accepted.as_ref().is_none_or(|ids| ids.contains(id));
        Some(Self([
            options.iter().map(|(name, ids)| (*name, ids.iter().any(takes))).collect(),
            (0..RANKS.len()).map(|rank| (RANKS[rank], options.iter().any(|(_, ids)| takes(&ids[rank])))).collect(),
            stats.iter().map(|stat| (*stat, rules.is_none_or(|rules| rules.allowed_stats.iter().any(|s| s == stat)))).collect(),
        ]))
    }

    fn press(&mut self, row: Row, name: &str) -> Result<()> {
        let row = &mut self.0[row as usize];
        // While everything counts, no button is lit. The first press picks only that one.
        let any = row.iter().all(|(_, on)| *on);
        if name == ANY {
            row.iter_mut().for_each(|(_, on)| *on = true);
            return Ok(());
        }
        if any {
            row.iter_mut().for_each(|(_, on)| *on = false);
        }
        let (_, on) = row.iter_mut().find(|(known, _)| *known == name).context("This item can't have that")?;
        *on = !*on;
        if row.iter().all(|(_, on)| !*on) {
            row.iter_mut().for_each(|(_, on)| *on = true);
        }
        Ok(())
    }

    fn rules(&self, id: u32) -> Option<EquipmentRules> {
        let [options, ranks, stats] = &self.0;
        if self.0.iter().flatten().all(|(_, on)| *on) {
            return None;
        }
        let ids: Vec<u32> = possible_rolls(id)?
            .0
            .iter()
            .zip(options)
            .filter(|(_, (_, on))| *on)
            .flat_map(|((_, ids), _)| ids.iter().zip(ranks).filter(|(_, (_, on))| *on).map(|(id, _)| *id))
            .collect();
        let names = |row: &[(&str, bool)]| {
            let on = row.iter().filter(|(_, on)| *on).map(|(name, _)| *name);
            if row.iter().all(|(_, on)| *on) { ANY.into() } else { on.collect::<Vec<_>>().join(", ") }
        };
        Some(EquipmentRules {
            support_passivity_id: *ids.first()?,
            support_name: format!("{} {}", names(options), names(ranks)),
            roll_count: 2,
            allowed_stats: stats.iter().filter(|(_, on)| *on).map(|(name, _)| (*name).into()).collect(),
            support_passivity_ids: (ids.len() > 1).then_some(ids),
        })
    }
}

/// The buttons of each row for the settings page, and which are lit. Nothing for an item that
/// has no support options.
pub fn watch_rows(watch: &Value) -> Option<[(Row, Vec<(&'static str, bool)>); 3]> {
    let id = watch["id"].as_u64()?.try_into().ok()?;
    let rules = serde_json::from_value::<Option<EquipmentRules>>(watch["rules"].clone()).ok()?;
    let Picks([options, ranks, stats]) = Picks::read(id, rules.as_ref())?;
    Some([(Row::Option, options), (Row::Rank, ranks), (Row::Stat, stats)].map(|(row, names)| {
        let any = names.iter().all(|(_, on)| *on);
        let names = names.into_iter().map(|(name, on)| (name, on && !any));
        (row, std::iter::once((ANY, any)).chain(names).collect())
    }))
}

pub fn edit_watch(raw: &mut Value, id: u32, edit: &WatchEdit) -> Result<()> {
    let mut doc = parse_settings_value(raw)?;
    match edit {
        WatchEdit::Remove => doc.watches.retain(|watch| watch.id != id),
        WatchEdit::Pick(row, name) => {
            let watch = doc
                .watches
                .iter_mut()
                .find(|watch| watch.id == id)
                .context("This item is no longer on the list")?;
            let mut picks = Picks::read(id, watch.rules.as_ref()).context("This item has no support options")?;
            picks.press(*row, name)?;
            watch.rules = picks.rules(id);
        }
    }
    validate_settings_doc(&doc)?;
    *raw = serde_json::to_value(&doc)?;
    Ok(())
}
