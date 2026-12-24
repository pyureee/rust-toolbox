//! Bounded, atomic per-root seen-listing history.

use anyhow::{Context, Result};
use indexmap::IndexMap;
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock},
};

pub const MAX_SEEN_ENTRIES: usize = 10_000;
pub const SEEN_MAX_AGE_MS: u64 = 7 * 86_400_000;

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
