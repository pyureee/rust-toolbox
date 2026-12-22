use super::format::{self, Packet};
use crate::ports::Millis;
use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    borrow::Cow,
    collections::VecDeque,
    io::Write,
    path::{Component, Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering},
        Arc, Mutex,
    },
};
use toolbox_core::{CompiledDefinition, CompiledFieldType, Dispatch, EventMetadata, FieldValue, Name};
#[derive(Clone, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Filters {
    pub allowlist: Vec<String>,
    pub blocklist: Vec<String>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Row {
    pub id: u64,
    pub name: String,
    pub fake: bool,
    pub timestamp: u64,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    pub packets: Vec<String>,
    pub rows: Vec<Row>,
    pub filters: Filters,
    pub paused: bool,
    pub log_server: bool,
    pub log_client: bool,
    pub max_log_size: usize,
    pub revision: u64,
    pub active: bool,
    pub open_requested: bool,
}
struct Data {
    original: Vec<(u16, Vec<u8>)>,
    pending: Vec<Packet>,
    packets: VecDeque<Packet>,
    // Retained packet IDs are a contiguous suffix ending at next_id.
    next_id: u64,
    filters: Filters,
    paused: bool,
    log_server: bool,
    log_client: bool,
    max: usize,
    revision: u64,
    open: bool,
}
impl Data {
    fn release_history(&mut self) {
        self.packets = VecDeque::new();
        self.pending = Vec::new();
    }
}
pub struct Store {
    path: PathBuf,
    data: Mutex<Value>,
}
impl Store {
    pub fn open(root: &Path) -> Result<Arc<Self>> {
        let path = root.join("savedData.json");
        let missing = !path.is_file();
        let data: Value = if !missing {
            serde_json::from_slice(&std::fs::read(&path)?)?
        } else {
            json!({"savedFilters":{}})
        };
        ensure!(
            data["savedFilters"].is_object(),
            "Packet Logger savedFilters must be an object"
        );
        let store = Arc::new(Self {
            path,
            data: Mutex::new(data),
        });
        if missing {
            store.transaction(|_| Ok(()))?;
        }
        Ok(store)
    }
    fn transaction(&self, edit: impl FnOnce(&mut Value) -> Result<()>) -> Result<()> {
        let mut data = self.data.lock().unwrap();
        let mut next = data.clone();
        edit(&mut next)?;
        let parent = self.path.parent().context("Missing logger directory")?;
        std::fs::create_dir_all(parent)?;
        let mut stage = tempfile::NamedTempFile::new_in(parent)?;
        stage.write_all(&serde_json::to_vec_pretty(&next)?)?;
        stage.as_file().sync_all()?;
        stage.persist(&self.path).map_err(|error| error.error)?;
        *data = next;
        Ok(())
    }
}
pub struct Capture {
    root: PathBuf,
    data: Mutex<Data>,
    store: Arc<Store>,
    clock: Millis,
    closed: AtomicBool,
    capture_mask: AtomicU8,
    generation: Arc<AtomicU64>,
}
fn file(root: &Path, name: &str) -> Result<PathBuf> {
    let path = Path::new(name);
    ensure!(
        !name.is_empty()
            && path.components().count() == 1
            && path
                .components()
                .all(|component| matches!(component, Component::Normal(_))),
        "Log filename must stay inside its directory"
    );
    Ok(root.join(path))
}
fn field(value: &FieldValue) -> Value {
    fn number(value: f64) -> Value {
        if value.is_finite() {
            serde_json::from_str(&super::hex::number(value)).unwrap()
        } else {
            Value::Null
        }
    }
    match value {
        FieldValue::UInt64(value) => json!(format!("{value}n")),
        FieldValue::Int64(value) => json!(format!("{value}n")),
        FieldValue::Float(value) => number(f64::from(*value)),
        FieldValue::Double(value) | FieldValue::Angle(value) => number(*value),
        FieldValue::Vec3(value) | FieldValue::Vec3fa(value) => {
            json!({"x":number(value.x),"y":number(value.y),"z":number(value.z)})
        }
        FieldValue::Array(values) => Value::Array(values.iter().map(field).collect()),
        FieldValue::Object(values) => Value::Object(
            values
                .iter()
                .map(|(name, value)| (name.to_string(), field(value)))
                .collect(),
        ),
        value => crate::game_model::value(value),
    }
}
fn ordered_field(value: &FieldValue, kind: &CompiledFieldType) -> Value {
    match (value, kind) {
        (FieldValue::Object(value), CompiledFieldType::Object(schema)) => ordered(value, schema),
        (
            FieldValue::Array(values),
            CompiledFieldType::Array {
                fields, subtype, ..
            },
        ) => Value::Array(
            values
                .iter()
                .map(|value| match value {
                    FieldValue::Object(value) => ordered(value, fields),
                    value => subtype
                        .as_ref()
                        .map(|kind| ordered_field(value, kind))
                        .unwrap_or_else(|| field(value)),
                })
                .collect(),
        ),
        _ => field(value),
    }
}
fn ordered(
    values: &std::collections::BTreeMap<Name, FieldValue>,
    schema: &[(Name, CompiledFieldType)],
) -> Value {
    let mut result = serde_json::Map::new();
    for (name, kind) in schema {
        if let Some(value) = values.get(name) {
            result.insert(name.to_string(), ordered_field(value, kind));
        }
    }
    for (name, value) in values {
        if !result.contains_key(&**name) {
            result.insert(name.to_string(), field(value));
        }
    }
    Value::Object(result)
}
impl Capture {
    pub fn new(root: &Path, clock: Millis, store: Arc<Store>) -> Arc<Self> {
        Self::new_with_generation(root, clock, store, Arc::new(AtomicU64::new(0)))
    }
    pub fn new_with_generation(
        root: &Path,
        clock: Millis,
        store: Arc<Store>,
        generation: Arc<AtomicU64>,
    ) -> Arc<Self> {
        Arc::new(Self {
            root: root.to_owned(),
            clock,
            store,
            closed: AtomicBool::new(false),
            capture_mask: AtomicU8::new(3),
            generation,
            data: Mutex::new(Data {
                original: vec![],
                pending: vec![],
                packets: VecDeque::new(),
                next_id: 0,
                filters: Filters::default(),
                paused: false,
                log_server: true,
                log_client: true,
                max: 200,
                revision: 0,
                open: false,
            }),
        })
    }
    fn bump(&self, data: &mut Data) {
        data.revision = data.revision.wrapping_add(1);
        self.generation.fetch_add(1, Ordering::Release);
    }
    fn sync_capture_mask(&self, data: &Data) {
        let mask = if self.closed.load(Ordering::Acquire) || data.paused {
            0
        } else {
            u8::from(data.log_client) | (u8::from(data.log_server) << 1)
        };
        self.capture_mask.store(mask, Ordering::Release);
    }
    pub fn snapshot(&self) -> Snapshot {
        let data = self.data.lock().unwrap();
        Snapshot {
            packets: data
                .packets
                .iter()
                .map(|packet| packet.name.clone())
                .collect(),
            filters: data.filters.clone(),
            rows: data
                .packets
                .iter()
                .enumerate()
                .map(|(index, packet)| Row {
                    id: data.next_id - (data.packets.len() - index - 1) as u64,
                    name: packet.name.clone(),
                    fake: packet.fake,
                    timestamp: packet.timestamp,
                })
                .collect(),
            paused: data.paused,
            log_server: data.log_server,
            log_client: data.log_client,
            max_log_size: data.max,
            revision: data.revision,
            active: !self.closed.load(Ordering::Acquire),
            open_requested: data.open,
        }
    }
    pub fn original(&self, code: u16, bytes: &[u8]) {
        if !self.closed.load(Ordering::Acquire) {
            self.data
                .lock()
                .unwrap()
                .original
                .push((code, bytes.to_vec()));
        }
    }
    pub fn original_for(&self, code: u16, bytes: &[u8], incoming: bool) {
        let bit = if incoming { 2 } else { 1 };
        if self.capture_mask.load(Ordering::Relaxed) & bit == 0 {
            return;
        }
        let mut data = self.data.lock().unwrap();
        if self.closed.load(Ordering::Acquire)
            || data.paused
            || (incoming && !data.log_server)
            || (!incoming && !data.log_client)
        {
            return;
        }
        data.original.push((code, bytes.to_vec()));
    }
    fn write_locked(
        data: &mut Data,
        clock: &Millis,
        dispatch: &Dispatch,
        code: u16,
        bytes: Cow<'_, [u8]>,
        incoming: bool,
        fake: bool,
    ) {
        if data.paused || (incoming && !data.log_server) || (!incoming && !data.log_client) {
            return;
        }
        let resolved = dispatch.resolve_message_ref(code);
        let fallback;
        let (name_ref, version): (&str, u32) = match resolved {
            Some((name, version)) => (name.as_ref(), version),
            None => {
                fallback = format!(
                    "*{}U_NEEDS_REMAP_{code:X}",
                    if incoming { "S" } else { "C" }
                );
                (&fallback, 0)
            }
        };
        if (!data.filters.allowlist.is_empty()
            && !data.filters.allowlist.iter().any(|entry| entry == name_ref))
            || data.filters.blocklist.iter().any(|entry| entry == name_ref)
        {
            return;
        }
        data.pending.push(Packet {
            code,
            name: name_ref.to_owned(),
            version,
            fake,
            data: bytes.into_owned(),
            timestamp: clock().saturating_add(500) / 1000,
        });
    }
    pub fn final_packet(
        &self,
        dispatch: &Dispatch,
        code: u16,
        bytes: &[u8],
        metadata: &EventMetadata,
    ) {
        let mask = self.capture_mask.load(Ordering::Relaxed);
        if mask == 0 {
            return;
        }
        let bit = if metadata.incoming { 2 } else { 1 };
        if mask & bit == 0 {
            return;
        }
        if metadata.fake {
            if !metadata.silenced {
                let mut data = self.data.lock().unwrap();
                Self::write_locked(
                    &mut data,
                    &self.clock,
                    dispatch,
                    code,
                    Cow::Borrowed(bytes),
                    metadata.incoming,
                    true,
                );
            }
            return;
        }
        let mut data = self.data.lock().unwrap();
        let original = data.original.pop();
        if let Some((code, bytes)) = original {
            Self::write_locked(
                &mut data,
                &self.clock,
                dispatch,
                code,
                Cow::Owned(bytes),
                metadata.incoming,
                false,
            );
        }
        if metadata.modified && !metadata.silenced {
            Self::write_locked(
                &mut data,
                &self.clock,
                dispatch,
                code,
                Cow::Borrowed(bytes),
                metadata.incoming,
                true,
            );
        }
    }
    fn advance_ids(data: &mut Data, count: usize) -> Result<()> {
        data.next_id = data
            .next_id
            .checked_add(u64::try_from(count)?)
            .context("Packet row ID exhausted")?;
        Ok(())
    }
    pub fn flush(&self) -> Result<()> {
        let mut data = self.data.lock().unwrap();
        if data.pending.is_empty() {
            return Ok(());
        }
        let length = data.pending.len();
        Self::advance_ids(&mut data, length)?;
        let (drop_retained, drop_pending) = if data.max == 0 {
            (0, 0)
        } else {
            let retained_room = data.max.saturating_sub(length);
            (data.packets.len().saturating_sub(retained_room), length.saturating_sub(data.max))
        };
        let data = &mut *data;
        data.packets.drain(..drop_retained);
        data.packets.extend(data.pending.drain(..).skip(drop_pending));
        self.bump(data);
        Ok(())
    }
    pub fn open_requested(&self) {
        let mut data = self.data.lock().unwrap();
        data.open = true;
        self.bump(&mut data);
    }
    pub fn acknowledge_open(&self) {
        let mut data = self.data.lock().unwrap();
        if data.open {
            data.open = false;
            self.generation.fetch_add(1, Ordering::Release);
        }
    }
    pub fn close(&self) {
        self.closed.store(true, Ordering::Release);
        self.capture_mask.store(0, Ordering::Release);
        let mut data = self.data.lock().unwrap();
        data.original.clear();
        data.pending.clear();
        self.bump(&mut data);
    }
    pub fn packets(&self) -> Vec<Packet> {
        self.data.lock().unwrap().packets.iter().cloned().collect()
    }
    pub fn detail(&self, dispatch: &mut Dispatch, index: usize) -> Result<Value> {
        let packet = self
            .data
            .lock()
            .unwrap()
            .packets
            .get(index)
            .cloned()
            .context("Packet index is out of range")?;
        Self::packet_detail(dispatch, packet)
    }
    pub fn detail_by_id(&self, dispatch: &mut Dispatch, id: u64) -> Result<Value> {
        let packet = {
            let data = self.data.lock().unwrap();
            let from_end = data.next_id.checked_sub(id).and_then(|offset| usize::try_from(offset).ok());
            let index = from_end.and_then(|offset| offset.checked_add(1))
                .and_then(|offset| data.packets.len().checked_sub(offset))
                .context("Packet has left the capture buffer")?;
            data.packets[index].clone()
        };
        Self::packet_detail(dispatch, packet)
    }
    fn packet_detail(dispatch: &mut Dispatch, packet: Packet) -> Result<Value> {
        let parsed = dispatch
            .definition_readable(&packet.name, u32::from(packet.version))
            .and_then(|readable| {
                ensure!(readable, "Packet definition is obsolete");
                dispatch.parse_packet(&packet.name, Some(u32::from(packet.version)), &packet.data)
            });
        let bad = parsed.is_err();
        let data = match parsed {
            Ok(fields) => match dispatch
                .get_compiled_definition(&packet.name, Some(packet.version))?
                .1
                .as_ref()
            {
                CompiledDefinition::Standard { fields: schema, .. } => ordered(&fields, schema),
                _ => Value::Object(
                    fields
                        .iter()
                        .map(|(name, value)| (name.to_string(), field(value)))
                        .collect(),
                ),
            },
            Err(_) => {
                json!({"Error":format!("Could not parse {}: No definition found.",packet.name)})
            }
        };
        let definition = dispatch
            .definition_source(&packet.name, u32::from(packet.version))
            .unwrap_or_else(|_| format!("No defintion found for packet: {}", packet.name));
        // Move the already-owned values. json! would serialize the decoded
        // tree and the potentially large hex/definition strings a second time.
        let mut result = serde_json::Map::with_capacity(9);
        result.insert("code".into(), packet.code.into());
        result.insert("name".into(), packet.name.into());
        result.insert("version".into(), packet.version.into());
        result.insert("fake".into(), packet.fake.into());
        result.insert("data".into(), data);
        result.insert("timestamp".into(), packet.timestamp.into());
        result.insert("hex".into(), super::hex::encode(&packet.data).into());
        result.insert("def".into(), definition.into());
        result.insert("badDef".into(), bad.into());
        Ok(Value::Object(result))
    }
    fn filter<'a>(data: &'a mut Data, name: &str) -> Result<&'a mut Vec<String>> {
        match name {
            "allowlist" => Ok(&mut data.filters.allowlist),
            "blocklist" => Ok(&mut data.filters.blocklist),
            _ => anyhow::bail!("Unknown packet filter list"),
        }
    }
    fn logs(&self) -> Result<Vec<String>> {
        let directory = self.root.join("logs");
        if !directory.is_dir() {
            return Ok(vec![]);
        }
        let mut files = vec![];
        for entry in std::fs::read_dir(directory)? {
            let entry = entry?;
            if entry.file_type()?.is_file() && entry.file_name() != ".gitignore" {
                files.push(entry.file_name().to_string_lossy().into_owned());
            }
        }
        files.sort();
        Ok(files)
    }
    pub fn action(&self, dispatch: &mut Dispatch, action: &str, args: &Value) -> Result<Value> {
        ensure!(
            !self.closed.load(Ordering::Acquire),
            "Packet Logger session is closed"
        );
        let text = |name: &str| {
            args[name]
                .as_str()
                .with_context(|| format!("Expected logger field {name}"))
        };
        let empty = json!({});
        let answer = match action.trim_start_matches('/') {
            "getHex" => return Ok(super::hex::read(text("hexx")?).value),
            "getPacketById" => {
                return self.detail_by_id(
                    dispatch,
                    args["id"].as_u64().context("Expected packet row ID")?,
                )
            }
            "acknowledgeOpen" => {
                self.acknowledge_open();
                empty
            }
            "syncState" => return Ok(serde_json::to_value(self.snapshot())?),
            "changeFilters" => {
                let mut data = self.data.lock().unwrap();
                let filters = Self::filter(&mut data, text("type")?)?;
                if let Some(entry) = args["entry"].as_str().filter(|entry| !entry.is_empty()) {
                    filters.push(entry.into());
                    filters.sort_by(|left, right| left.encode_utf16().cmp(right.encode_utf16()));
                } else {
                    let index = args["index"].as_i64().context("Expected filter index")?;
                    let at = if index < 0 {
                        filters.len().saturating_sub(index.unsigned_abs() as usize)
                    } else {
                        index as usize
                    };
                    if at < filters.len() {
                        filters.remove(at);
                    }
                }
                self.bump(&mut data);
                empty
            }
            "clearFilters" => {
                let mut data = self.data.lock().unwrap();
                Self::filter(&mut data, text("type")?)?.clear();
                self.bump(&mut data);
                empty
            }
            "pause" => {
                let mut data = self.data.lock().unwrap();
                data.paused = !data.paused;
                if data.paused {
                    data.original.clear();
                }
                self.sync_capture_mask(&data);
                self.bump(&mut data);
                empty
            }
            "filterGroup" => {
                let mut data = self.data.lock().unwrap();
                if let Some(enabled) = args["logServer"].as_bool() {
                    data.log_server = enabled;
                }
                if let Some(enabled) = args["logClient"].as_bool() {
                    data.log_client = enabled;
                }
                self.sync_capture_mask(&data);
                self.bump(&mut data);
                empty
            }
            "clearLog" => {
                let mut data = self.data.lock().unwrap();
                data.release_history();
                self.bump(&mut data);
                empty
            }
            "setMaxLogSize" => {
                let mut data = self.data.lock().unwrap();
                let value = &args["size"];
                let value = if value == false {
                    0.
                } else {
                    crate::js_number::number(value)
                };
                ensure!(
                    value.is_finite()
                        && value >= 0.
                        && value.fract() == 0.
                        && value <= usize::MAX as f64,
                    "Invalid maximum log size"
                );
                data.max = value as usize;
                self.bump(&mut data);
                empty
            }
            "saveFilters" => {
                let filters = self.data.lock().unwrap().filters.clone();
                let name = text("name")?;
                self.store.transaction(|data| {
                    data["savedFilters"]
                        .as_object_mut()
                        .context("Missing saved filters")?
                        .insert(name.into(), serde_json::to_value(filters)?);
                    Ok(())
                })?;
                empty
            }
            "savedFilters" => json!(self.store.data.lock().unwrap()["savedFilters"]
                .as_object()
                .context("Missing saved filters")?
                .keys()
                .collect::<Vec<_>>()),
            "loadFilters" => {
                let name = text("selectedTemplate")?;
                let filters: Filters = serde_json::from_value(
                    self.store.data.lock().unwrap()["savedFilters"]
                        .get(name)
                        .cloned()
                        .context("Saved filter does not exist")?,
                )?;
                let mut data = self.data.lock().unwrap();
                data.filters = filters;
                self.bump(&mut data);
                empty
            }
            "saveLogs" => {
                let filename = format!("{}.bin", text("name")?);
                let directory = self.root.join("logs");
                let path = file(&directory, &filename)?;
                let bytes = format::encode(&self.packets())?;
                std::fs::create_dir_all(&directory)?;
                let mut stage = tempfile::NamedTempFile::new_in(&directory)?;
                stage.write_all(&bytes)?;
                stage.as_file().sync_all()?;
                stage.persist(path).map_err(|error| error.error)?;
                empty
            }
            "savedLogs" => json!(self.logs()?),
            "loadLogs" => {
                let path = file(&self.root.join("logs"), text("logname")?)?;
                let file = std::fs::File::open(path)?;
                ensure!(
                    file.metadata()?.len() <= 256 * 1024 * 1024,
                    "Packet log exceeds the file limit"
                );
                let mut bytes = vec![];
                use std::io::Read;
                file.take(256 * 1024 * 1024 + 1).read_to_end(&mut bytes)?;
                let packets = format::decode(&bytes)?;
                let mut data = self.data.lock().unwrap();
                Self::advance_ids(&mut data, packets.len())?;
                data.packets = packets.into();
                data.paused = true;
                data.original.clear();
                self.sync_capture_mask(&data);
                self.bump(&mut data);
                empty
            }
            "deleteFromSaved" => {
                let name = text("name")?;
                match text("type")? {
                    "savedLogs" => {
                        std::fs::remove_file(file(&self.root.join("logs"), name)?)?;
                        json!(self.logs()?)
                    }
                    "savedFilters" => {
                        self.store.transaction(|data| {
                            data["savedFilters"]
                                .as_object_mut()
                                .context("Missing saved filters")?
                                .remove(name);
                            Ok(())
                        })?;
                        json!(self.store.data.lock().unwrap()["savedFilters"]
                            .as_object()
                            .unwrap()
                            .keys()
                            .collect::<Vec<_>>())
                    }
                    _ => anyhow::bail!("Unknown saved logger collection"),
                }
            }
            "getPacketData" => {
                let index =
                    usize::try_from(args["index"].as_u64().context("Expected packet index")?)?;
                json!(serde_json::to_string(&self.detail(dispatch, index)?)?)
            }
            _ => anyhow::bail!("Unknown Packet Logger action {action}"),
        };
        Ok(answer)
    }
}

#[cfg(test)]
mod backend_capture_tests {
    use super::*;
    use std::{hint::black_box, mem::size_of, time::Instant};

    fn fixture(root: &Path) -> Arc<Capture> {
        Capture::new(root, Arc::new(|| 0), Store::open(root).unwrap())
    }

    fn row(value: u64) -> Packet {
        Packet {
            code: 1, name: "fixture".into(), version: 1, fake: false,
            data: value.to_le_bytes().to_vec(), timestamp: value,
        }
    }

    #[test]
    fn rolling_batches_preserve_ids_and_keep_only_the_newest_rows() {
        let tmp = tempfile::tempdir().unwrap();
        let capture = fixture(tmp.path());
        {
            let mut data = capture.data.lock().unwrap();
            data.max = 3;
            data.pending.extend((0..2).map(row));
        }
        capture.flush().unwrap();
        assert_eq!(capture.snapshot().rows.iter().map(|row| row.id).collect::<Vec<_>>(), [1,2]);
        capture.data.lock().unwrap().pending.extend((2..12).map(row));
        capture.flush().unwrap();
        assert_eq!(capture.snapshot().rows.iter().map(|row| row.id).collect::<Vec<_>>(), [10,11,12]);
        assert_eq!(capture.packets().iter().map(|row| row.timestamp).collect::<Vec<_>>(), [9,10,11]);
        capture.data.lock().unwrap().pending.push(row(12));
        capture.flush().unwrap();
        assert_eq!(capture.snapshot().rows.iter().map(|row| row.id).collect::<Vec<_>>(), [11,12,13]);
    }

    #[test]
    #[ignore = "Offline packet-capture backend A/B benchmark"]
    fn rolling_capture_backend_benchmark() {
        fn legacy_flush(packets: &mut Vec<Packet>, ids: &mut Vec<u64>, pending: &mut Vec<Packet>, max: usize, id: &mut u64) {
            let next: Vec<_> = (*id+1..=*id+pending.len() as u64).collect();
            *id += pending.len() as u64;
            ids.extend(next);
            packets.extend(std::mem::take(pending));
            let remove = packets.len().saturating_sub(max);
            packets.drain(..remove);
            ids.drain(..remove);
        }
        let tmp = tempfile::tempdir().unwrap();
        for max in [200, 10000] {
            let mut before = Vec::new();
            let mut after = Vec::new();
            for _ in 0..7 {
                let (mut packets,mut ids,mut pending,mut id) = (Vec::new(),Vec::new(),Vec::new(),0);
                pending.extend((0..max as u64).map(row));
                legacy_flush(&mut packets,&mut ids,&mut pending,max,&mut id);
                let clock = Instant::now();
                for i in 0..4000 {
                    pending.push(row(i));
                    legacy_flush(&mut packets,&mut ids,&mut pending,max,&mut id);
                }
                before.push(clock.elapsed().as_secs_f64()*1e9/4000.0);
                let capture=fixture(tmp.path());
                {
                    let mut data = capture.data.lock().unwrap();
                    data.max=max;
                    data.pending.extend((0..max as u64).map(row));
                }
                capture.flush().unwrap();
                let clock=Instant::now();
                for i in 0..4000 {
                    capture.data.lock().unwrap().pending.push(row(i));
                    capture.flush().unwrap();
                }
                after.push(clock.elapsed().as_secs_f64()*1e9/4000.0);
                assert_eq!(capture.packets(),packets);
                assert_eq!(capture.snapshot().rows.iter().map(|row| row.id).collect::<Vec<_>>(),ids);
                black_box(capture);
            }
            before.sort_by(f64::total_cmp); after.sort_by(f64::total_cmp);
            println!("Capture cap {max}: {:.1} -> {:.1} ns per append+flush",before[3],after[3]);
        }
        let mut packets:Vec<Packet>=Vec::new();
        let mut ids=Vec::new();
        let mut pending=(0..120_000).map(row).collect::<Vec<_>>();
        let mut next=0;
        legacy_flush(&mut packets,&mut ids,&mut pending,120_000,&mut next);
        packets.clear(); ids.clear(); pending.clear();
        let old=packets.capacity()*size_of::<Packet>() + ids.capacity()*size_of::<u64>() + pending.capacity()*size_of::<Packet>();
        let capture=fixture(tmp.path());
        {
            let mut data = capture.data.lock().unwrap();
            data.max = 120_000;
            data.pending.extend((0..120_000).map(row));
        }
        capture.flush().unwrap();
        let mut data = capture.data.lock().unwrap();
        assert_eq!(data.next_id, 120_000);
        data.release_history();
        let new = (data.packets.capacity()+data.pending.capacity())*size_of::<Packet>();
        assert_eq!(new, 0);
        assert_eq!(data.next_id, 120_000);
        println!("Metadata buffer capacity after clearing 120000 captured rows: {old} -> {new} bytes");
    }
}

