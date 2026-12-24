//! Bounded native Trade Broker packet capture (`bw capture on/off`), off by default.

use anyhow::{Context, Result};
use chrono::Utc;
use serde_json::{json, Value};
use std::{
    fs::{self, File, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
};

pub const CAPTURE_BYTE_LIMIT: usize = 4 * 1024 * 1024;
pub const CAPTURE_DURATION_MS: u64 = 90_000;

pub struct Capture {
    root: PathBuf,
    file_path: Option<PathBuf>,
    handle: Option<File>,
    bytes: usize,
    seq: u64,
}

impl Capture {
    pub fn new(mod_dir: PathBuf) -> Self {
        Self {
            root: mod_dir,
            file_path: None,
            handle: None,
            bytes: 0,
            seq: 0,
        }
    }

    pub fn active(&self) -> bool {
        self.handle.is_some()
    }

    pub fn start(
        &mut self,
        protocol: u32,
        publisher: &str,
        server_id: &Value,
        language: &str,
    ) -> Result<String> {
        self.stop();
        let dir = self.root.join("logs");
        fs::create_dir_all(&dir)?;
        self.seq = self.seq.wrapping_add(1);
        let stamp = Utc::now()
            .format("%Y-%m-%dT%H-%M-%S-%3fZ")
            .to_string();
        let suffix = format!("{:06x}", (std::process::id() as u64 ^ (self.seq * 0x9E37)) & 0xFF_FFFF);
        let path = dir.join(format!("broker-{stamp}-{suffix}.jsonl"));
        let file = OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&path)
            .with_context(|| format!("Creating capture file {}", path.display()))?;
        self.file_path = Some(path.clone());
        self.handle = Some(file);
        self.bytes = 0;

        let start_record = json!({
            "event": "START",
            "protocol": protocol,
            "publisher": publisher,
            "server": server_id,
            "language": language,
        });
        if let Some((reason, _)) = self.write_record(start_record) {
            anyhow::bail!("Broker capture could not start: {reason}");
        }
        Ok(file_basename(&path))
    }

    /// Writes one JSONL record. Returns `Some((reason, basename))` if capture
    /// auto-stopped due to the 4 MB limit or a write error.
    pub fn write_record(&mut self, mut record: Value) -> Option<(String, String)> {
        if !self.active() {
            return None;
        }
        if let Some(obj) = record.as_object_mut() {
            obj.insert("at".into(), json!(Utc::now().to_rfc3339()));
        }
        let Ok(mut line) = serde_json::to_string(&record) else {
            let file = self.stop().unwrap_or_default();
            return Some(("write failed: serialize error".into(), file));
        };
        line.push('\n');
        let line_bytes = line.as_bytes();
        if self.bytes + line_bytes.len() > CAPTURE_BYTE_LIMIT {
            let file = self.stop().unwrap_or_default();
            return Some(("4 MB limit".into(), file));
        }
        if let Some(handle) = self.handle.as_mut() {
            if let Err(err) = handle.write_all(line_bytes) {
                let file = self.stop().unwrap_or_default();
                return Some((format!("write failed: {err}"), file));
            }
            self.bytes += line_bytes.len();
        }
        None
    }

    pub fn stop(&mut self) -> Option<String> {
        let handle = self.handle.take()?;
        drop(handle);
        self.bytes = 0;
        self.file_path.as_deref().map(file_basename)
    }
}

fn file_basename(path: &Path) -> String {
    path.file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("broker.jsonl")
        .to_owned()
}
