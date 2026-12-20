use crate::shinra::Preferences;
use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
};
#[derive(Default)]
pub(crate) struct AutoUploads(Mutex<Option<std::sync::mpsc::SyncSender<Vec<UploadTask>>>>);

impl AutoUploads {
    pub(crate) fn submit(&self, tasks: Vec<UploadTask>) -> Result<()> {
        let mut worker = self.0.lock().unwrap();
        let sender = if let Some(sender) = worker.as_ref() {
            sender
        } else {
            let (sender, receiver) = std::sync::mpsc::sync_channel::<Vec<UploadTask>>(4);
            std::thread::Builder::new()
                .name("shinra-uploads".into())
                .spawn(move || {
                    for fight in receiver {
                        for task in fight {
                            let _ = task.execute();
                        }
                    }
                })?;
            worker.insert(sender)
        };
        sender.try_send(tasks).map_err(|error| match error {
            std::sync::mpsc::TrySendError::Full(_) => anyhow::anyhow!("Shinra upload queue is full"),
            std::sync::mpsc::TrySendError::Disconnected(_) => {
                anyhow::anyhow!("Shinra upload worker stopped")
            }
        })
    }
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub enum ExportKind {
    Excel,
    Json,
    Csv,
    Packets,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct HistoryEntry {
    pub time: String,
    pub boss: String,
    pub path: String,
    pub kind: ExportKind,
    pub status: String,
}
pub struct ExportTask {
    pub(crate) fight: toolbox_meter::document::Fight,
    pub(crate) settings: Preferences,
    pub(crate) resources: PathBuf,
    pub(crate) history: PathBuf,
    pub(crate) kind: ExportKind,
    pub(crate) serial: Arc<Mutex<()>>,
}
pub fn default_allowed_areas() -> serde_json::Value {
    serde_json::from_str(
        r#"[{"AreaId":735,"BossIds":[]},{"AreaId":935,"BossIds":[]},{"AreaId":950,"BossIds":[1000,2000,3000,4000]},{"AreaId":794,"BossIds":[]},{"AreaId":994,"BossIds":[]},{"AreaId":970,"BossIds":[]},{"AreaId":770,"BossIds":[]},{"AreaId":916,"BossIds":[1000,91606]},{"AreaId":710,"BossIds":[3000]},{"AreaId":716,"BossIds":[1000]},{"AreaId":969,"BossIds":[76903]},{"AreaId":769,"BossIds":[76903]},{"AreaId":455,"BossIds":[300]},{"AreaId":766,"BossIds":[76619]},{"AreaId":760,"BossIds":[3000]},{"AreaId":860,"BossIds":[3000]},{"AreaId":739,"BossIds":[]},{"AreaId":939,"BossIds":[]},{"AreaId":720,"BossIds":[]},{"AreaId":920,"BossIds":[]}]"#,
    )
    .unwrap_or_default()
}
pub struct UploadTask {
    pub(crate) fight: Arc<toolbox_meter::document::Fight>,
    pub(crate) server: toolbox_meter::preferences::Server,
    pub(crate) history: PathBuf,
    pub(crate) serial: Arc<Mutex<()>>,
}
pub struct GlyphUploadTask {
    pub server: toolbox_meter::preferences::Server,
    pub payload: serde_json::Value,
    pub serial: Arc<Mutex<()>>,
}
impl GlyphUploadTask {
    pub fn execute(self) -> Result<()> {
        let _guard = self.serial.lock().unwrap();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        runtime.block_on(async {
            let url = reqwest::Url::parse(self.server.glyph_url.trim())?;
            anyhow::ensure!(
                matches!(url.scheme(), "http" | "https"),
                "Glyph URL must use HTTP or HTTPS"
            );
            let client = reqwest::Client::builder()
                .no_hickory_dns()
                .timeout(std::time::Duration::from_secs(40))
                .build()?;
            let mut request = client
                .post(url)
                .header("Content-Type", "application/json")
                .body(serde_json::to_vec(&self.payload)?);
            if !self.server.token.is_empty() {
                request = request.header("X-Auth-Token", &self.server.token);
            }
            if !self.server.username.is_empty() {
                request = request.header("X-Auth-Username", &self.server.username);
            }
            request.send().await?.error_for_status()?;
            Ok(())
        })
    }
}
impl UploadTask {
    pub fn execute(self) -> Result<String> {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        let result = runtime.block_on(async {
            let url = reqwest::Url::parse(&self.server.upload_url)?;
            anyhow::ensure!(
                matches!(url.scheme(), "http" | "https"),
                "Upload URL must use HTTP or HTTPS"
            );
            let client = reqwest::Client::builder()
                .no_hickory_dns()
                .timeout(std::time::Duration::from_secs(40))
                .build()?;
            if !self.server.allowed_area_url.trim().is_empty() {
                let allowed: serde_json::Value =
                    match client.get(&self.server.allowed_area_url).send().await {
                        Ok(response) => match response.error_for_status() {
                            Ok(ok) => match ok.text().await {
                                Ok(text) => serde_json::from_str(&text)
                                    .unwrap_or_else(|_| default_allowed_areas()),
                                Err(_) => default_allowed_areas(),
                            },
                            Err(_) => default_allowed_areas(),
                        },
                        Err(_) => default_allowed_areas(),
                    };
                let matches = allowed.as_array().is_some_and(|rows| {
                    rows.iter().any(|row| {
                        let area = row
                            .get("AreaId")
                            .or_else(|| row.get("areaId"))
                            .and_then(|value| value.as_u64());
                        let bosses = row
                            .get("BossIds")
                            .or_else(|| row.get("bossIds"))
                            .and_then(|value| value.as_array());
                        area == Some(self.fight.zone as u64)
                            && bosses.is_none_or(|ids| {
                                ids.is_empty()
                                    || ids
                                        .iter()
                                        .any(|id| id.as_u64() == Some(self.fight.template as u64))
                            })
                    })
                });
                anyhow::ensure!(
                    matches,
                    "This boss is not accepted by the selected upload server"
                );
            }
            let server_delta = if let Some(host) = url.host_str() {
                let host_with_port = match url.port() {
                    Some(port) => format!("{host}:{port}"),
                    None => host.to_owned(),
                };
                let server_time_url = format!("{}://{host_with_port}/api/shinra/servertime", url.scheme());
                match client.get(&server_time_url).send().await {
                    Ok(response) => response
                        .headers()
                        .get(reqwest::header::DATE)
                        .and_then(|value| value.to_str().ok())
                        .and_then(|text| chrono::DateTime::parse_from_rfc2822(text).ok())
                        .map(|server_time| server_time.timestamp() - chrono::Utc::now().timestamp())
                        .unwrap_or(0),
                    Err(_) => 0,
                }
            } else {
                0
            };
            let mut body = self.fight.base.clone();
            if server_delta != 0 {
                if let Some(epoch) = body.get("encounterUnixEpoch").and_then(|value| value.as_i64()) {
                    body["encounterUnixEpoch"] = serde_json::json!(epoch + server_delta);
                }
            }
            if self
                .server
                .upload_url
                .to_ascii_lowercase()
                .contains("enragedon")
            {
                if let Some(members) = body["members"].as_array_mut() {
                    for member in members {
                        if let Some(player) =
                            self.fight.record["players"].as_array().and_then(|players| {
                                players.iter().find(|player| {
                                    player["playerId"] == member["playerId"]
                                        && player["playerServerId"] == member["playerServerId"]
                                })
                            })
                        {
                            member["dealtSkillLog"] = player["dealtSkillLog"].clone();
                        }
                    }
                }
            }
            let payload = serde_json::to_vec(&body)?;
            let mut response_text = None;
            let mut last_error: Option<anyhow::Error> = None;
            for _attempt in 1..=3 {
                let mut request = client
                    .post(url.clone())
                    .header("Content-Type", "application/json")
                    .header("X-Local-Time", chrono::Utc::now().timestamp().to_string())
                    .body(payload.clone());
                if !self.server.token.is_empty() {
                    request = request.header("X-Auth-Token", &self.server.token);
                }
                if !self.server.username.is_empty() {
                    request = request.header("X-Auth-Username", &self.server.username);
                }
                match request.send().await {
                    Ok(response) => match response.error_for_status() {
                        Ok(ok) => match ok.text().await {
                            Ok(text) => {
                                response_text = Some(text);
                                break;
                            }
                            Err(error) => last_error = Some(error.into()),
                        },
                        Err(error) => last_error = Some(error.into()),
                    },
                    Err(error) => last_error = Some(error.into()),
                }
            }
            let response: serde_json::Value = serde_json::from_str(
                &response_text
                    .ok_or_else(|| last_error.unwrap_or_else(|| anyhow::anyhow!("Upload failed")))?,
            )?;
            let link = response["id"]
                .as_str()
                .or_else(|| response["url"].as_str())
                .filter(|link| link.starts_with("https://") || link.starts_with("http://"))
                .ok_or_else(|| {
                    anyhow::anyhow!(
                        "{}",
                        response["message"]
                            .as_str()
                            .unwrap_or("Upload server returned no report link")
                    )
                })?;
            Ok::<_, anyhow::Error>(link.to_owned())
        });
        let _guard = self.serial.lock().unwrap();
        let mut entries: Vec<HistoryEntry> = std::fs::read(&self.history)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        entries.push(HistoryEntry {
            time: chrono::Local::now().to_rfc3339(),
            boss: self.fight.boss.clone(),
            path: result
                .as_ref()
                .cloned()
                .unwrap_or_else(|_| self.server.upload_url.clone()),
            kind: ExportKind::Json,
            status: result
                .as_ref()
                .map(|_| "Uploaded".into())
                .unwrap_or_else(|error| format!("{error:#}")),
        });
        if entries.len() > 1000 {
            entries.drain(..entries.len() - 1000);
        }
        crate::desktop::write_json(&self.history, &entries)?;
        result
    }
}
impl ExportTask {
    pub fn execute(self) -> Result<PathBuf> {
        let _guard = self.serial.lock().unwrap();
        let now = chrono::Local::now();
        let extension = match self.kind {
            ExportKind::Excel => "xlsx",
            ExportKind::Json => "7z",
            ExportKind::Csv => "csv",
            ExportKind::Packets => "jsonl",
        };
        let path =
            toolbox_meter::files::export_path(&self.fight, &self.settings, "", extension, now);
        if path.exists() {
            return Ok(path);
        }
        let result = (|| {
            match self.kind {
                ExportKind::Excel => toolbox_meter::files::xlsx_with_options(
                    &self.fight,
                    &path,
                    &self.resources,
                    self.settings.advanced.excel_cma_seconds,
                )?,
                ExportKind::Json => toolbox_meter::files::json7z(&self.fight, &path)?,
                ExportKind::Csv | ExportKind::Packets => {
                    if let Some(parent) = path.parent() {
                        std::fs::create_dir_all(parent)?;
                    }
                    let mut file = std::fs::OpenOptions::new()
                        .write(true)
                        .create_new(true)
                        .open(&path)?;
                    use std::io::Write;
                    if matches!(self.kind, ExportKind::Csv) {
                        file.write_all(toolbox_meter::export::csv(&self.fight.summary).as_bytes())?;
                    } else {
                        for hit in &self.fight.hits {
                            serde_json::to_writer(&mut file, hit)?;
                            file.write_all(b"\n")?;
                        }
                    }
                }
            }
            Ok::<_, anyhow::Error>(())
        })();
        let mut entries: Vec<HistoryEntry> = std::fs::read(&self.history)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        entries.push(HistoryEntry {
            time: now.to_rfc3339(),
            boss: self.fight.boss,
            path: path.to_string_lossy().into(),
            kind: self.kind,
            status: result
                .as_ref()
                .map(|_| "Saved".into())
                .unwrap_or_else(|error| format!("{error:#}")),
        });
        if entries.len() > 1000 {
            entries.drain(..entries.len() - 1000);
        }
        crate::desktop::write_json(&self.history, &entries)?;
        result?;
        Ok(path)
    }
}
