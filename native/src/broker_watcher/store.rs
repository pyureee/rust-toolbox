//! Validated settings schema and bounded, atomic per-root seen-listing history.

use crate::broker_watcher::catalog::{
    default_981035_watch, is_valid_stat_name, SUPPORT_ROLL_STAT_FAMILIES,
};
use anyhow::{ensure, Context, Result};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use indexmap::IndexMap;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::{HashMap, HashSet},
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock},
};

pub const MIN_INTERVAL_SECONDS: u64 = 10;
pub const MAX_INTERVAL_SECONDS: u64 = 3600;
pub const DEFAULT_INTERVAL_SECONDS: u64 = 60;
pub const MAX_SEEN_ENTRIES: usize = 10_000;
pub const SEEN_MAX_AGE_MS: u64 = 7 * 86_400_000;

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

/// A change to one watched item, made on the settings page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WatchEdit {
    Remove,
    /// Pick a stat, or stop picking it.
    Stat(String),
}

pub(crate) fn edit_watch(raw: &mut Value, id: u32, edit: &WatchEdit) -> Result<()> {
    let mut doc = parse_settings_value(raw)?;
    match edit {
        WatchEdit::Remove => doc.watches.retain(|watch| watch.id != id),
        WatchEdit::Stat(name) => {
            let picked = &mut doc
                .watches
                .iter_mut()
                .find(|watch| watch.id == id)
                .and_then(|watch| watch.rules.as_mut())
                .context("This item is no longer on the list")?
                .allowed_stats;
            if picked.contains(name) {
                ensure!(picked.len() > 1, "Pick at least one stat");
                picked.retain(|stat| stat != name);
            } else {
                picked.push(name.clone());
                picked.sort_by_key(|stat| SUPPORT_ROLL_STAT_FAMILIES.iter().position(|s| s == stat));
            }
        }
    }
    validate_settings_doc(&doc)?;
    *raw = serde_json::to_value(&doc)?;
    Ok(())
}

#[derive(Serialize, Deserialize)]
struct SeenFile {
    seen: Vec<(String, u64)>,
}

struct SeenInner {
    path: PathBuf,
    entries: IndexMap<String, u64>,
}

#[derive(Clone)]
pub struct SeenStore {
    inner: Arc<Mutex<SeenInner>>,
}

static ROOTS: OnceLock<Mutex<HashMap<PathBuf, Arc<Mutex<SeenInner>>>>> = OnceLock::new();

impl SeenStore {
    pub fn open(mod_dir: &Path, now_ms: u64) -> Result<Self> {
        let canonical = fs::canonicalize(mod_dir).unwrap_or_else(|_| mod_dir.to_path_buf());
        let state_file = mod_dir.join("state.json");
        let roots = ROOTS.get_or_init(|| Mutex::new(HashMap::new()));
        let mut map = roots.lock().unwrap();
        if let Some(shared) = map.get(&canonical) {
            return Ok(Self {
                inner: Arc::clone(shared),
            });
        }

        let mut entries = IndexMap::new();
        if state_file.exists() {
            let bytes = fs::read(&state_file)
                .with_context(|| format!("Reading {}", state_file.display()))?;
            let text = String::from_utf8_lossy(&bytes);
            let stripped = text.strip_prefix('\u{feff}').unwrap_or(&text);
            let parsed: SeenFile =
                serde_json::from_str(stripped).context("Invalid notification state.json.")?;
            for (key, at) in parsed.seen {
                entries.insert(key, at);
            }
        }
        prune_entries(&mut entries, now_ms);

        let inner = Arc::new(Mutex::new(SeenInner {
            path: state_file,
            entries,
        }));
        map.insert(canonical, Arc::clone(&inner));
        Ok(Self { inner })
    }

    pub fn prune(&self, now_ms: u64) {
        let mut inner = self.inner.lock().unwrap();
        prune_entries(&mut inner.entries, now_ms);
    }

    pub fn contains(&self, key: &str) -> bool {
        self.inner.lock().unwrap().entries.contains_key(key)
    }

    pub fn record_and_save(&self, keys: &[String], now_ms: u64) -> Result<()> {
        let (path, snapshot) = {
            let mut inner = self.inner.lock().unwrap();
            for key in keys {
                inner.entries.insert(key.clone(), now_ms);
            }
            prune_entries(&mut inner.entries, now_ms);
            let snapshot: Vec<(String, u64)> = inner
                .entries
                .iter()
                .map(|(k, &v)| (k.clone(), v))
                .collect();
            (inner.path.clone(), snapshot)
        };
        write_seen_file(&path, &snapshot)
    }
}

fn prune_entries(entries: &mut IndexMap<String, u64>, now_ms: u64) {
    let oldest = now_ms.saturating_sub(SEEN_MAX_AGE_MS);
    entries.retain(|_, &mut at| at >= oldest);
    while entries.len() > MAX_SEEN_ENTRIES {
        entries.shift_remove_index(0);
    }
}

fn write_seen_file(path: &Path, entries: &[(String, u64)]) -> Result<()> {
    let parent = path.parent().context("Missing broker-watcher state parent")?;
    fs::create_dir_all(parent)?;
    let mut staged = tempfile::NamedTempFile::new_in(parent)?;
    let mut payload = serde_json::to_vec_pretty(&SeenFile {
        seen: entries.to_vec(),
    })?;
    payload.push(b'\n');
    staged.write_all(&payload)?;
    staged.as_file().sync_all()?;
    staged
        .persist(path)
        .context("Saving broker-watcher state.json")?;
    Ok(())
}
