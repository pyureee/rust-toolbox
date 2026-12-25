//! Translations that were made before, so that the same text isn't sent again.
use crate::{context::now, text::code};
use anyhow::{Context as _, Result};
use toolbox_plugin::desktop;
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, HashMap},
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, Weak},
    time::{Duration, Instant},
};

/// Where a mod folder keeps them.
pub fn file(modules: &Path) -> PathBuf {
    modules.join(crate::ID).join("data/translation-cache.json")
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Limits {
    size: usize,
    /// Minutes between saves, 0 for never.
    minutes: f64,
    /// Saves early after this many new ones.
    threshold: f64,
    /// The part that is thrown out when it is full.
    cleanup: f64,
}
impl Default for Limits {
    fn default() -> Self {
        Self { size: 20_000, minutes: 10., threshold: 100., cleanup: 0.2 }
    }
}
struct Found {
    result: String,
    time: u64,
    used: u64,
}
#[derive(Default)]
struct Inner {
    entries: HashMap<String, Found>,
    /// Keys by when they were last used, oldest first.
    order: BTreeMap<u64, String>,
    next: u64,
    limits: Limits,
    hits: u64,
    misses: u64,
    saves: u64,
    added: u64,
    since_save: f64,
    revision: u64,
    saved: u64,
    last_save: Option<Instant>,
}
pub struct Cache {
    path: PathBuf,
    inner: Mutex<Inner>,
    /// Only one save at a time.
    saving: Mutex<()>,
}

/// `RECV:en:de:text`. Older files say `zh`.
fn key_parts(key: &str) -> Option<(&str, &str, &str, &str)> {
    let (way, rest) = key.split_once(':').filter(|(way, _)| matches!(*way, "SEND" | "RECV")).unwrap_or(("", key));
    let (from, rest) = rest.split_once(':')?;
    let (to, text) = rest.split_once(':')?;
    (!from.is_empty() && !to.is_empty()).then_some((way, code(from), code(to), text))
}
fn tidy_key(key: &str) -> String {
    match key_parts(key) {
        Some(("", from, to, text)) => format!("{from}:{to}:{text}"),
        Some((way, from, to, text)) => format!("{way}:{from}:{to}:{text}"),
        None => key.into(),
    }
}
pub fn key(sending: bool, from: &str, to: &str, text: &str) -> String {
    format!("{}:{}:{}:{text}", if sending { "SEND" } else { "RECV" }, code(from), code(to))
}
fn short(text: &str) -> String {
    let mut letters = text.chars();
    let start: String = letters.by_ref().take(50).collect();
    if letters.next().is_some() { start + "..." } else { start }
}

impl Inner {
    fn touch(&mut self, key: &str) {
        self.next += 1;
        let used = self.next;
        if let Some(found) = self.entries.get_mut(key) {
            if let Some(key) = self.order.remove(&std::mem::replace(&mut found.used, used)) {
                self.order.insert(used, key);
            }
            self.revision += 1;
        }
    }
    fn insert(&mut self, key: String, result: String, time: u64) {
        self.next += 1;
        let used = self.next;
        if let Some(old) = self.entries.insert(key.clone(), Found { result, time, used }) {
            self.order.remove(&old.used);
        }
        self.order.insert(used, key);
        self.revision += 1;
    }
    fn remove(&mut self, key: &str) {
        if let Some(found) = self.entries.remove(key) {
            self.order.remove(&found.used);
            self.revision += 1;
        }
    }
    fn trim(&mut self, size: usize) -> bool {
        let mut any = false;
        while self.entries.len() > size {
            let Some((_, key)) = self.order.pop_first() else { break };
            self.entries.remove(&key);
            self.revision += 1;
            any = true;
        }
        any
    }
    /// Newest first.
    fn iter(&self) -> impl Iterator<Item = (&str, &Found)> {
        self.order.values().rev().filter_map(|key| Some((key.as_str(), self.entries.get(key)?)))
    }
    fn is_changed(&self) -> bool {
        self.revision != self.saved
    }
}
impl Cache {
    /// Reads the file, if there is one. A broken one counts as empty.
    pub fn open(path: &Path) -> Arc<Self> {
        let mut inner = Inner { last_save: Some(Instant::now()), ..Inner::default() };
        let saved: Option<Vec<Value>> = fs::read(path).ok().and_then(|raw| serde_json::from_slice(&raw).ok());
        let mut entries: Vec<(Option<u64>, String, String, u64)> = saved
            .into_iter()
            .flatten()
            .filter_map(|entry| {
                let (key, result) = (entry["key"].as_str()?, entry["result"].as_str()?);
                let usable = !key.is_empty() && !result.is_empty();
                usable.then(|| (entry["lru"].as_u64(), key.to_owned(), result.to_owned(), entry["time"].as_u64().unwrap_or_else(now)))
            })
            .collect();
        if entries.iter().all(|(rank, ..)| rank.is_some()) {
            entries.sort_by_key(|(rank, ..)| *rank);
        }
        let mut renamed = false;
        // The file has the newest first. If two become the same, the newer one stays.
        for (_, key, result, time) in entries.into_iter().rev() {
            let tidy = tidy_key(&key);
            renamed |= tidy != key || inner.entries.contains_key(&tidy);
            inner.insert(tidy, result, time);
        }
        if !renamed {
            inner.saved = inner.revision;
        }
        Arc::new(Self { path: path.into(), inner: Mutex::new(inner), saving: Mutex::default() })
    }
    /// The one cache for a file that all games use together.
    pub fn shared(path: &Path) -> Arc<Self> {
        static OPEN: Mutex<Vec<Weak<Cache>>> = Mutex::new(vec![]);
        let mut open = OPEN.lock().unwrap();
        open.retain(|cache| cache.strong_count() > 0);
        if let Some(cache) = open.iter().filter_map(Weak::upgrade).find(|cache| cache.path == path) {
            return cache;
        }
        let cache = Self::open(path);
        open.push(Arc::downgrade(&cache));
        cache
    }
    /// Takes over the settings.
    pub fn configure(&self, settings: &Value) {
        let known = Limits::default();
        let number = |key: &str, otherwise: f64| settings[key].as_f64().unwrap_or(otherwise);
        let mut inner = self.inner.lock().unwrap();
        inner.limits = Limits {
            size: settings["maxSize"].as_u64().filter(|size| *size > 0).map_or(known.size, |size| size as usize),
            minutes: number("autoSaveInterval", known.minutes),
            threshold: number("writeThreshold", known.threshold),
            cleanup: number("cleanupPercentage", known.cleanup),
        };
        let size = inner.limits.size;
        inner.trim(size);
    }
    pub fn get(&self, key: &str) -> Option<String> {
        let mut inner = self.inner.lock().unwrap();
        let found = inner.entries.get(key).map(|found| found.result.clone());
        match found {
            Some(_) => {
                inner.hits += 1;
                inner.touch(key);
            }
            None => inner.misses += 1,
        }
        found
    }
    /// Keeps a translation. Returns whether it is time to save.
    pub fn set(&self, key: &str, result: &str) -> bool {
        let mut inner = self.inner.lock().unwrap();
        let mut cleaned = false;
        let (size, limits) = (inner.entries.len(), inner.limits);
        if !inner.entries.contains_key(key) {
            if size >= limits.size {
                let part = (limits.size as f64 * limits.cleanup) as usize;
                cleaned = inner.trim(size.saturating_sub(part.max(1).max(size - limits.size + 1)));
            }
            inner.added += 1;
        }
        inner.insert(key.into(), result.into(), now());
        inner.since_save += 1.;
        let save = cleaned || inner.since_save >= limits.threshold;
        if save {
            inner.since_save = 0.;
        }
        save
    }
    /// How long until the next save by the clock, if there is one.
    pub fn next_save(&self) -> Option<Duration> {
        let inner = self.inner.lock().unwrap();
        let every = Duration::try_from_secs_f64(inner.limits.minutes * 60.).ok().filter(|every| !every.is_zero())?;
        Some(every.saturating_sub(inner.last_save.map_or(Duration::ZERO, |last| last.elapsed())))
    }
    /// Writes the file if something changed.
    pub fn save(&self) -> Result<()> {
        let _one = self.saving.lock().unwrap();
        let (raw, revision) = {
            let mut inner = self.inner.lock().unwrap();
            inner.last_save = Some(Instant::now());
            if !inner.is_changed() {
                return Ok(());
            }
            // One entry in a line, as the original has it.
            let lines: Vec<String> = inner
                .iter()
                .enumerate()
                .map(|(rank, (key, found))| json!({"key":key,"result":found.result,"time":found.time,"lru":rank}).to_string())
                .collect();
            (format!("[{}]", lines.join(",\n")), inner.revision)
        };
        desktop::write_bytes(&self.path, raw.as_bytes()).context("Saving the translations")?;
        let mut inner = self.inner.lock().unwrap();
        inner.saved = revision;
        inner.saves += 1;
        Ok(())
    }
    pub fn revision(&self) -> u64 {
        let inner = self.inner.lock().unwrap();
        inner.revision.wrapping_add(inner.misses).wrapping_add(inner.saves)
    }
    pub fn stats(&self) -> Value {
        let inner = self.inner.lock().unwrap();
        json!({
            "size": inner.entries.len(),
            "most": inner.limits.size,
            "hits": inner.hits,
            "misses": inner.misses,
            "saves": inner.saves,
            "added": inner.added,
            "changed": inner.is_changed(),
        })
    }
    /// The newest translations with this text in them.
    pub fn search(&self, text: &str, most: usize) -> Vec<Value> {
        let text = text.trim().to_lowercase();
        if text.is_empty() {
            return vec![];
        }
        let inner = self.inner.lock().unwrap();
        inner
            .iter()
            .filter(|(key, found)| has(key, found, &text))
            .take(most)
            .map(|(key, found)| {
                let (way, from, to, original) = key_parts(key).unwrap_or(("", "", "", key));
                json!({"way":way,"from":from,"to":to,"text":short(original),"result":short(&found.result),"time":found.time})
            })
            .collect()
    }
    /// Forgets the ones from or to a language, or with a text in them. Returns how many.
    pub fn forget(&self, by: &str, value: &str) -> usize {
        let mut inner = self.inner.lock().unwrap();
        let (language, text) = (code(value.trim()), value.to_lowercase());
        let gone: Vec<String> = inner
            .iter()
            .filter(|(key, found)| match by {
                "from" => key_parts(key).is_some_and(|(_, from, ..)| from == language),
                "to" => key_parts(key).is_some_and(|(_, _, to, _)| to == language),
                "text" => !text.trim().is_empty() && has(key, found, &text),
                "all" => true,
                _ => false,
            })
            .map(|(key, _)| key.to_owned())
            .collect();
        gone.iter().for_each(|key| inner.remove(key));
        gone.len()
    }
    /// What the settings page asks for, and its answer.
    pub fn order(&self, order: &Value) -> Option<Value> {
        let text = order["text"].as_str().unwrap_or_default();
        let saved = |more: Value| match self.save() {
            Ok(()) => more,
            Err(error) => json!({"error":format!("{error:#}")}),
        };
        Some(match order["cache"].as_str()? {
            "search" => json!({"found":self.search(text, 50)}),
            "forget" => {
                let count = self.forget(order["by"].as_str().unwrap_or_default(), text);
                saved(json!({"forgot":count}))
            }
            "save" => saved(json!({"saved":true})),
            _ => return None,
        })
    }
}
fn has(key: &str, found: &Found, text: &str) -> bool {
    key.to_lowercase().contains(text) || found.result.to_lowercase().contains(text)
}
impl Drop for Cache {
    fn drop(&mut self) {
        let _ = self.save();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_remembers_across_starts_and_drops_the_oldest() -> Result<()> {
        let folder = tempfile::tempdir()?;
        let path = file(folder.path());
        let cache = Cache::open(&path);
        cache.configure(&json!({"maxSize":4,"cleanupPercentage":0.5,"writeThreshold":3}));
        let name = |n: u32| key(false, "en", "de", &format!("text: {n}"));
        assert_eq!([1, 2, 3, 4].map(|n| cache.set(&name(n), &format!("Text {n}"))), [false, false, true, false]);
        assert_eq!(cache.get(&name(1)).as_deref(), Some("Text 1"));
        // Full: half of it goes, the ones not used for the longest time.
        assert!(cache.set(&name(5), "Text 5"));
        assert_eq!([1, 2, 3, 4, 5].map(|n| cache.get(&name(n)).is_some()), [true, false, false, true, true]);
        cache.save()?;
        cache.get(&name(1));
        drop(cache);
        let raw = fs::read_to_string(&path)?;
        assert!(raw.starts_with("[{\"key\":\"RECV:en:de:text: 1\"") && raw.lines().count() == 3, "{raw}");
        let cache = Cache::open(&path);
        assert_eq!(cache.stats()["changed"], false);
        cache.configure(&json!({"maxSize":1}));
        assert_eq!(cache.get(&name(1)).as_deref(), Some("Text 1"));
        assert_eq!(cache.stats()["size"], 1);
        Ok(())
    }
    #[test]
    fn older_files_are_understood() -> Result<()> {
        let folder = tempfile::tempdir()?;
        let path = folder.path().join("old.json");
        fs::write(&path, r#"[{"key":"SEND:en:zh:a:b","result":"new"},{"key":"SEND:en:zh-Hans:a:b","result":"old"},{"key":"","result":"x"},{"key":"ko:zh-TW:c","result":"d"}]"#)?;
        let cache = Cache::open(&path);
        assert_eq!(cache.get(&key(true, "en", "zh", "a:b")).as_deref(), Some("new"));
        assert_eq!(cache.search("C", 50)[0]["to"], "zh-Hant");
        assert_eq!((cache.forget("to", "zh-TW"), cache.forget("from", "ko"), cache.forget("text", " ")), (1, 0, 0));
        assert_eq!(cache.order(&json!({"cache":"forget","by":"text","text":"NEW"})), Some(json!({"forgot":1})));
        assert_eq!(fs::read_to_string(&path)?, "[]");
        fs::write(&path, "broken")?;
        assert_eq!(Cache::open(&path).stats()["size"], 0);
        Ok(())
    }
}
