use anyhow::{anyhow, bail, Context, Result};
use base64::Engine as _;
use flate2::{Compress, Compression, Decompress, FlushCompress, FlushDecompress, Status};
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::Path;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ParsedDefFilename {
    pub name: String,
    pub version: u32,
    pub platform: Option<String>,
    pub def_type: String,
}

pub fn parse_definition_filename(file: &str) -> Option<ParsedDefFilename> {
    let base = Path::new(file)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or(file);
    let parts: Vec<&str> = base.split('.').collect();
    if parts.len() != 3 && parts.len() != 4 {
        return None;
    }
    let name = parts[0];
    if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        return None;
    }
    let version: u32 = parts[1].parse().ok()?;
    let (platform, def_type) = if parts.len() == 4 {
        let plat = parts[2];
        if plat.is_empty() || !plat.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            return None;
        }
        (Some(plat.to_string()), parts[3])
    } else {
        (None, parts[2])
    };
    if def_type != "def" && def_type != "js" {
        return None;
    }
    Some(ParsedDefFilename {
        name: name.to_string(),
        version,
        platform,
        def_type: def_type.to_string(),
    })
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DefField {
    pub depth: usize,
    pub name: String,
    pub field_type: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PacketDefinition {
    pub name: String,
    pub version: u32,
    pub platform: Option<String>,
    pub def_type: String,
    pub is_custom: bool,
    pub readable: bool,
    pub writeable: bool,
    pub fields: Vec<DefField>,
    pub raw_source: String,
}

pub fn parse_def_text(content: &str) -> Vec<DefField> {
    let mut fields = Vec::new();
    for raw_line in content.lines() {
        let line_no_comment = raw_line.split('#').next().unwrap_or("");
        let trimmed = line_no_comment.trim();
        if trimmed.is_empty() {
            continue;
        }
        // Count leading "- " markers or indentation
        let mut depth = 0usize;
        let mut rest = trimmed;
        while let Some(stripped) = rest.strip_prefix('-') {
            depth += 1;
            rest = stripped.trim_start();
        }
        let tokens: Vec<&str> = rest.split_whitespace().collect();
        if tokens.len() >= 2 {
            let field_type = tokens[0].to_string();
            let name = tokens[1].to_string();
            fields.push(DefField {
                depth,
                name,
                field_type,
            });
        }
    }
    fields
}

pub fn parse_opcode_map_text(content: &str) -> Result<BTreeMap<String, u16>> {
    let mut map = BTreeMap::new();
    for (idx, raw_line) in content.lines().enumerate() {
        let line = raw_line.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        let parts: Vec<&str> = line.split('=').map(|s| s.trim()).collect();
        let tokens: Vec<&str> = if parts.len() == 2 && !parts[0].is_empty() && !parts[1].is_empty()
        {
            parts
        } else {
            line.split_whitespace().collect()
        };
        if tokens.len() != 2 {
            bail!("Malformed opcode map line {}: {}", idx + 1, raw_line);
        }
        let name = tokens[0].to_string();
        let code_str = tokens[1];
        let code = if let Some(hex) = code_str
            .strip_prefix("0x")
            .or_else(|| code_str.strip_prefix("0X"))
        {
            u16::from_str_radix(hex, 16)
                .with_context(|| format!("Invalid hex opcode on line {}", idx + 1))?
        } else {
            code_str
                .parse::<u16>()
                .with_context(|| format!("Invalid opcode number on line {}", idx + 1))?
        };
        map.insert(name, code);
    }
    Ok(map)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DefMeta {
    pub version: u32,
    pub readable: bool,
    pub writeable: bool,
    pub is_custom: bool,
    pub is_js: bool,
}

const ARCHIVE_BLOCK: usize = 64;
const DEF_READABLE: u8 = 1 << 0;
const DEF_WRITEABLE: u8 = 1 << 1;
const DEF_CUSTOM: u8 = 1 << 2;
const DEF_JS: u8 = 1 << 3;

#[derive(Debug, Clone, Copy)]
struct ArchivedDefEntry {
    name_idx: u32,
    version: u32,
    flags: u8,
    /// 0 = None, else 1 + index into `platforms`.
    platform_id: u8,
}

/// Deflate-blocked archive of bundled & custom packet definitions.
/// Keeps all ~1,500+ definitions in ~170 KB with ~6 allocations instead of ~1.5 MiB
/// across 22,000+ allocations, decompressing only the ~120 definitions actually compiled.
#[derive(Debug, Clone, Default)]
struct ArchivedDefs {
    names_data: String,
    names_ends: Vec<u32>,
    platforms: Vec<String>,
    entries: Vec<ArchivedDefEntry>,
    /// `(end_offset_in_data, uncompressed_len)` per `ARCHIVE_BLOCK` entries.
    blocks: Vec<(u32, u32)>,
    data: Vec<u8>,
}

impl ArchivedDefs {
    fn from_messages(messages: BTreeMap<String, BTreeMap<u32, PacketDefinition>>) -> Self {
        if messages.is_empty() {
            return Self::default();
        }
        let mut names_data = String::new();
        let mut names_ends = Vec::with_capacity(messages.len());
        let mut platforms: Vec<String> = Vec::new();
        let mut entries = Vec::new();
        let mut sources: Vec<String> = Vec::new();

        for (name, versions) in messages {
            if versions.is_empty() {
                continue;
            }
            let name_idx = u32::try_from(names_ends.len()).expect("Protocol name table overflow");
            names_data.push_str(&name);
            names_ends.push(u32::try_from(names_data.len()).expect("Protocol name slab overflow"));
            for (version, def) in versions {
                let flags = u8::from(def.readable) * DEF_READABLE
                    | u8::from(def.writeable) * DEF_WRITEABLE
                    | u8::from(def.is_custom) * DEF_CUSTOM
                    | u8::from(def.def_type == "js") * DEF_JS;
                let platform_id = match def.platform {
                    None => 0,
                    Some(plat) => {
                        if let Some(pos) = platforms.iter().position(|p| p == &plat) {
                            (pos + 1) as u8
                        } else {
                            platforms.push(plat);
                            u8::try_from(platforms.len()).expect("Protocol platform table overflow")
                        }
                    }
                };
                entries.push(ArchivedDefEntry {
                    name_idx,
                    version,
                    flags,
                    platform_id,
                });
                sources.push(def.raw_source);
            }
        }

        let mut blocks = Vec::with_capacity(entries.len().div_ceil(ARCHIVE_BLOCK));
        let mut data = Vec::new();
        let mut deflate = Compress::new(Compression::default(), false);
        let mut scratch = Vec::with_capacity(16 * 1024);

        for chunk in sources.chunks(ARCHIVE_BLOCK) {
            scratch.clear();
            for src in chunk {
                let len = u32::try_from(src.len()).expect("Protocol def exceeds 4 GiB");
                scratch.extend_from_slice(&len.to_le_bytes());
                scratch.extend_from_slice(src.as_bytes());
            }
            deflate.reset();
            let mut consumed = 0usize;
            let mut reserve = (scratch.len() / 2).max(256);
            loop {
                data.reserve(reserve);
                let before_in = deflate.total_in();
                let status = deflate
                    .compress_vec(&scratch[consumed..], &mut data, FlushCompress::Finish)
                    .expect("Deflate compress failed");
                consumed += (deflate.total_in() - before_in) as usize;
                match status {
                    Status::StreamEnd => break,
                    Status::Ok | Status::BufError => {
                        reserve = (scratch.len() - consumed).max(256) + 64;
                    }
                }
            }
            blocks.push((
                u32::try_from(data.len()).expect("Protocol archive exceeds 4 GiB"),
                u32::try_from(scratch.len()).expect("Protocol block exceeds 4 GiB"),
            ));
        }

        names_data.shrink_to_fit();
        names_ends.shrink_to_fit();
        platforms.shrink_to_fit();
        entries.shrink_to_fit();
        blocks.shrink_to_fit();
        data.shrink_to_fit();

        Self {
            names_data,
            names_ends,
            platforms,
            entries,
            blocks,
            data,
        }
    }

    #[inline]
    fn name_at(&self, idx: usize) -> &str {
        let start = if idx == 0 {
            0
        } else {
            self.names_ends[idx - 1] as usize
        };
        &self.names_data[start..self.names_ends[idx] as usize]
    }

    fn find_name(&self, name: &str) -> Option<u32> {
        let mut lo = 0usize;
        let mut hi = self.names_ends.len();
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            match self.name_at(mid).cmp(name) {
                std::cmp::Ordering::Less => lo = mid + 1,
                std::cmp::Ordering::Greater => hi = mid,
                std::cmp::Ordering::Equal => return Some(mid as u32),
            }
        }
        None
    }

    fn find_entry(&self, name: &str, version: Option<u32>) -> Result<(usize, ArchivedDefEntry)> {
        let name_idx = self
            .find_name(name)
            .ok_or_else(|| anyhow!("no definition found for message {}", name))?;
        let start = self.entries.partition_point(|e| e.name_idx < name_idx);
        let end = self.entries.partition_point(|e| e.name_idx <= name_idx);
        if start >= end {
            return Err(anyhow!("no versions for message {}", name));
        }
        let slice = &self.entries[start..end];
        let latest_ver = slice[slice.len() - 1].version;
        let target_ver = version.unwrap_or(latest_ver);
        let rel = slice
            .binary_search_by_key(&target_ver, |e| e.version)
            .map_err(|_| {
                if target_ver < latest_ver {
                    anyhow!(
                        "version {} of message {} is outdated (latest {})",
                        target_ver,
                        name,
                        latest_ver
                    )
                } else {
                    anyhow!(
                        "no definition found for message {} version {}",
                        name,
                        target_ver
                    )
                }
            })?;
        Ok((start + rel, slice[rel]))
    }

    fn decompress_source(&self, entry_idx: usize) -> Result<String> {
        let block = entry_idx / ARCHIVE_BLOCK;
        let slot = entry_idx % ARCHIVE_BLOCK;
        let start = block.checked_sub(1).map_or(0, |b| self.blocks[b].0) as usize;
        let (end, size) = self.blocks[block];
        let mut buf = Vec::with_capacity(size as usize);
        Decompress::new(false)
            .decompress_vec(&self.data[start..end as usize], &mut buf, FlushDecompress::Finish)
            .context("Protocol definition decompression failed")?;
        let mut offset = 0usize;
        for i in 0..=slot {
            let len = u32::from_le_bytes(
                buf.get(offset..offset + 4)
                    .and_then(|b| b.try_into().ok())
                    .context("Corrupt protocol archive frame")?,
            ) as usize;
            let body_start = offset + 4;
            let body_end = body_start + len;
            let slice = buf
                .get(body_start..body_end)
                .context("Truncated protocol archive frame")?;
            if i == slot {
                return Ok(std::str::from_utf8(slice)
                    .context("Invalid UTF-8 in protocol archive")?
                    .to_owned());
            }
            offset = body_end;
        }
        bail!("Missing protocol archive slot")
    }

    fn resolve_meta(&self, name: &str, version: Option<u32>) -> Result<DefMeta> {
        let (_, entry) = self.find_entry(name, version)?;
        Ok(DefMeta {
            version: entry.version,
            readable: (entry.flags & DEF_READABLE) != 0,
            writeable: (entry.flags & DEF_WRITEABLE) != 0,
            is_custom: (entry.flags & DEF_CUSTOM) != 0,
            is_js: (entry.flags & DEF_JS) != 0,
        })
    }

    fn resolve_definition(&self, name: &str, version: Option<u32>) -> Result<PacketDefinition> {
        let (idx, entry) = self.find_entry(name, version)?;
        let raw_source = self.decompress_source(idx)?;
        let platform = if entry.platform_id == 0 {
            None
        } else {
            Some(self.platforms[(entry.platform_id - 1) as usize].clone())
        };
        Ok(PacketDefinition {
            name: self.name_at(entry.name_idx as usize).to_owned(),
            version: entry.version,
            platform,
            def_type: if (entry.flags & DEF_JS) != 0 {
                "js".to_owned()
            } else {
                "def".to_owned()
            },
            is_custom: (entry.flags & DEF_CUSTOM) != 0,
            readable: (entry.flags & DEF_READABLE) != 0,
            writeable: (entry.flags & DEF_WRITEABLE) != 0,
            fields: Vec::new(),
            raw_source,
        })
    }

    fn message_count(&self) -> usize {
        self.names_ends.len()
    }

    fn heap_bytes(&self) -> usize {
        self.names_data.capacity()
            + self.names_ends.capacity() * std::mem::size_of::<u32>()
            + self.platforms.capacity() * std::mem::size_of::<String>()
            + self.platforms.iter().map(String::capacity).sum::<usize>()
            + self.entries.capacity() * std::mem::size_of::<ArchivedDefEntry>()
            + self.blocks.capacity() * std::mem::size_of::<(u32, u32)>()
            + self.data.capacity()
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ProtocolCatalog {
    pub bundled_opcode_maps: BTreeMap<String, BTreeMap<String, u16>>,
    pub custom_opcode_maps: BTreeMap<String, BTreeMap<String, u16>>,
    pub bundled_def_count: usize,
    pub bundled_js_def_count: usize,
    pub custom_def_count: usize,
    pub default_definitions: HashSet<String>,
    pub lowest_default_versions: HashMap<String, u32>,
    pub messages: BTreeMap<String, BTreeMap<u32, PacketDefinition>>,
    #[serde(skip)]
    archived: ArchivedDefs,
}

#[derive(Deserialize)]
struct RawDeprecationEntry {
    #[serde(default)]
    min: Option<u32>,
    #[serde(default)]
    max: Option<u32>,
    #[serde(default)]
    readable: Option<bool>,
}

#[derive(Deserialize)]
struct RawProtocolData<'a> {
    #[serde(borrow, default)]
    maps: BTreeMap<Cow<'a, str>, BTreeMap<Cow<'a, str>, u64>>,
    #[serde(borrow, default)]
    deprecated: HashMap<Cow<'a, str>, HashMap<Cow<'a, str>, RawDeprecationEntry>>,
    #[serde(borrow, default)]
    protocol: BTreeMap<Cow<'a, str>, Cow<'a, str>>,
}

impl ProtocolCatalog {
    pub fn load(data_folder: &Path, platform: &str, major_patch_version: u32) -> Result<Self> {
        Self::load_for_protocol(data_folder, platform, major_patch_version, None)
    }

    pub fn load_for_protocol(
        data_folder: &Path,
        platform: &str,
        major_patch_version: u32,
        protocol_version: Option<&str>,
    ) -> Result<Self> {
        let data_json_path = data_folder.join("data.json");
        let raw_json = fs::read_to_string(&data_json_path)
            .with_context(|| format!("Failed to read {}", data_json_path.display()))?;
        let data: RawProtocolData<'_> =
            serde_json::from_str(&raw_json).context("Invalid data.json")?;

        let mut catalog = ProtocolCatalog::default();

        // 1. Load bundled opcode maps (filtered when a protocol version is specified).
        for (ver, map_entries) in data.maps {
            if protocol_version.is_some_and(|want| ver.as_ref() != want) {
                continue;
            }
            let mut op_map = BTreeMap::new();
            for (op_name, code_u64) in map_entries {
                if let Ok(code_u16) = u16::try_from(code_u64) {
                    op_map.insert(op_name.into_owned(), code_u16);
                }
            }
            catalog
                .bundled_opcode_maps
                .insert(ver.into_owned(), op_map);
        }

        // 2. Load custom opcode maps in data/opcodes/protocol.<ver>.map
        let opcodes_dir = data_folder.join("opcodes");
        if opcodes_dir.is_dir() {
            if let Some(want) = protocol_version {
                let path = opcodes_dir.join(format!("protocol.{want}.map"));
                if path.is_file() {
                    let content = fs::read_to_string(&path)?;
                    let parsed_map = parse_opcode_map_text(&content)?;
                    catalog
                        .custom_opcode_maps
                        .insert(want.to_string(), parsed_map);
                }
            } else {
                for entry in fs::read_dir(&opcodes_dir)?.flatten() {
                    let fname = entry.file_name();
                    let Some(fname_str) = fname.to_str() else {
                        continue;
                    };
                    if let Some(ver) = fname_str
                        .strip_prefix("protocol.")
                        .and_then(|s| s.strip_suffix(".map"))
                    {
                        let content = fs::read_to_string(entry.path())?;
                        let parsed_map = parse_opcode_map_text(&content)?;
                        catalog
                            .custom_opcode_maps
                            .insert(ver.to_string(), parsed_map);
                    }
                }
            }
        }

        let defs_dir = data_folder.join("definitions");
        let custom_def_entries = if defs_dir.is_dir() {
            let mut entries: Vec<_> = fs::read_dir(&defs_dir)?.flatten().collect();
            entries.sort_by_key(|e| e.file_name());
            entries
        } else {
            Vec::new()
        };
        let has_custom_defs = !custom_def_entries.is_empty();

        // 3. Load default bundle definitions from data.protocol
        let mut decode_buf = Vec::with_capacity(4096);
        for (file, b64_str) in &data.protocol {
            let Some(parsed) = parse_definition_filename(file) else {
                continue;
            };
            if has_custom_defs {
                catalog
                    .default_definitions
                    .insert(format!("{}.{}", parsed.name, parsed.version));
                catalog
                    .lowest_default_versions
                    .entry(parsed.name.clone())
                    .and_modify(|v| *v = (*v).min(parsed.version))
                    .or_insert(parsed.version);
            }
            if parsed.def_type == "js" {
                catalog.bundled_js_def_count += 1;
            } else {
                catalog.bundled_def_count += 1;
            }

            if parsed
                .platform
                .as_deref()
                .map(|p| p == platform)
                .unwrap_or(true)
            {
                decode_buf.clear();
                base64::engine::general_purpose::STANDARD
                    .decode_vec(b64_str.as_bytes(), &mut decode_buf)
                    .with_context(|| format!("Invalid base64 for definition {}", file))?;
                let raw_text = std::str::from_utf8(&decode_buf)
                    .with_context(|| format!("Invalid UTF-8 in definition {}", file))?;
                let def_text = raw_text.to_owned();
                let (readable, writeable) = compute_deprecation_flags(
                    &data.deprecated,
                    &parsed.name,
                    parsed.version,
                    major_patch_version,
                );
                let overwrite = parsed.platform.is_some();
                catalog.insert_definition(
                    PacketDefinition {
                        name: parsed.name,
                        version: parsed.version,
                        platform: parsed.platform,
                        def_type: parsed.def_type,
                        is_custom: false,
                        readable,
                        writeable,
                        fields: Vec::new(),
                        raw_source: def_text,
                    },
                    overwrite,
                );
            }
        }

        // 4. Load custom definitions from data/definitions
        if has_custom_defs {
            for entry in custom_def_entries {
                let fname = entry.file_name();
                let Some(fname_str) = fname.to_str() else {
                    continue;
                };
                let Some(parsed) = parse_definition_filename(fname_str) else {
                    continue;
                };

                if parsed.version != 0 {
                    if let Some(&lowest) = catalog.lowest_default_versions.get(&parsed.name) {
                        if parsed.version < lowest {
                            continue;
                        }
                    }
                }

                let def_text = fs::read_to_string(entry.path())?;
                catalog.custom_def_count += 1;

                if parsed
                    .platform
                    .as_deref()
                    .map(|p| p == platform)
                    .unwrap_or(true)
                {
                    let (readable, writeable) = compute_deprecation_flags(
                        &data.deprecated,
                        &parsed.name,
                        parsed.version,
                        major_patch_version,
                    );
                    let overwrite = parsed.platform.is_some();
                    let is_custom = !catalog
                        .default_definitions
                        .contains(&format!("{}.{}", parsed.name, parsed.version));
                    catalog.insert_definition(
                        PacketDefinition {
                            name: parsed.name,
                            version: parsed.version,
                            platform: parsed.platform,
                            def_type: parsed.def_type,
                            is_custom,
                            readable,
                            writeable,
                            fields: Vec::new(),
                            raw_source: def_text,
                        },
                        overwrite,
                    );
                }
            }
        }

        // Load-only deduplication indices; no runtime consumer reads them after load().
        catalog.default_definitions.clear();
        catalog.default_definitions.shrink_to_fit();
        catalog.lowest_default_versions.clear();
        catalog.lowest_default_versions.shrink_to_fit();
        // Pack all loaded definitions into a compressed block archive so only the ~120
        // definitions compiled in a session are ever inflated.
        catalog.archived = ArchivedDefs::from_messages(std::mem::take(&mut catalog.messages));
        Ok(catalog)
    }

    pub fn message_count(&self) -> usize {
        if self.archived.message_count() == 0 {
            self.messages.len()
        } else if self.messages.is_empty() {
            self.archived.message_count()
        } else {
            let extra = self
                .messages
                .keys()
                .filter(|name| self.archived.find_name(name).is_none())
                .count();
            self.archived.message_count() + extra
        }
    }

    pub fn archived_heap_bytes(&self) -> usize {
        self.archived.heap_bytes()
    }

    fn shrink_definitions(&mut self) {
        for versions in self.messages.values_mut() {
            for def in versions.values_mut() {
                def.name.shrink_to_fit();
                def.def_type.shrink_to_fit();
                def.raw_source.shrink_to_fit();
                if let Some(platform) = &mut def.platform {
                    platform.shrink_to_fit();
                }
                def.fields.shrink_to_fit();
            }
        }
    }

    /// Drops opcode maps for all protocol versions other than `protocol_version`
    /// and trims definition string capacities after startup validation.
    pub fn retain_protocol_version(&mut self, protocol_version: &str) {
        self.bundled_opcode_maps
            .retain(|ver, _| ver == protocol_version);
        self.custom_opcode_maps
            .retain(|ver, _| ver == protocol_version);
        self.shrink_definitions();
    }

    pub fn has_opcode_map(&self, protocol_version: &str) -> bool {
        self.bundled_opcode_maps
            .get(protocol_version)
            .is_some_and(|map| !map.is_empty())
            || self
                .custom_opcode_maps
                .get(protocol_version)
                .is_some_and(|map| !map.is_empty())
    }

    fn insert_definition(&mut self, def: PacketDefinition, overwrite: bool) {
        let versions = self.messages.entry(def.name.clone()).or_default();
        if overwrite || !versions.contains_key(&def.version) {
            versions.insert(def.version, def);
        }
    }

    /// Matches `LoadProtocolMap(dataFolder, version)` in `bin/proxy.js`:
    /// `Object.assign(customMap, baseMap)` -> baseMap overwrites customMap on duplicate keys.
    pub fn merged_opcode_map(&self, protocol_version: &str) -> BTreeMap<String, u16> {
        let mut merged = self
            .custom_opcode_maps
            .get(protocol_version)
            .cloned()
            .unwrap_or_default();
        if let Some(base) = self.bundled_opcode_maps.get(protocol_version) {
            for (k, v) in base {
                merged.insert(k.clone(), *v);
            }
        }
        merged
    }

    /// Resolves version and deprecation flags without decompressing the definition source.
    pub fn resolve_meta(&self, name: &str, version: Option<u32>) -> Result<DefMeta> {
        if let Some(versions) = self.messages.get(name) {
            let (&latest_ver, _) = versions
                .iter()
                .next_back()
                .ok_or_else(|| anyhow!("no versions for message {}", name))?;
            let target_ver = version.unwrap_or(latest_ver);
            let def = versions.get(&target_ver).ok_or_else(|| {
                if target_ver < latest_ver {
                    anyhow!(
                        "version {} of message {} is outdated (latest {})",
                        target_ver,
                        name,
                        latest_ver
                    )
                } else {
                    anyhow!(
                        "no definition found for message {} version {}",
                        name,
                        target_ver
                    )
                }
            })?;
            return Ok(DefMeta {
                version: def.version,
                readable: def.readable,
                writeable: def.writeable,
                is_custom: def.is_custom,
                is_js: def.def_type == "js",
            });
        }
        self.archived.resolve_meta(name, version)
    }

    pub fn resolve_definition(
        &self,
        name: &str,
        version: Option<u32>,
    ) -> Result<Cow<'_, PacketDefinition>> {
        if let Some(versions) = self.messages.get(name) {
            let (&latest_ver, _) = versions
                .iter()
                .next_back()
                .ok_or_else(|| anyhow!("no versions for message {}", name))?;
            let target_ver = version.unwrap_or(latest_ver);
            let def = versions.get(&target_ver).ok_or_else(|| {
                if target_ver < latest_ver {
                    anyhow!(
                        "version {} of message {} is outdated (latest {})",
                        target_ver,
                        name,
                        latest_ver
                    )
                } else {
                    anyhow!(
                        "no definition found for message {} version {}",
                        name,
                        target_ver
                    )
                }
            })?;
            return Ok(Cow::Borrowed(def));
        }
        self.archived
            .resolve_definition(name, version)
            .map(Cow::Owned)
    }
}

#[cfg(test)]
mod load_for_protocol_tests {
    use super::*;

    #[test]
    fn load_for_protocol_matches_load_plus_retain_and_has_opcode_map() {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path();
        fs::create_dir_all(data.join("opcodes")).unwrap();
        fs::create_dir_all(data.join("definitions")).unwrap();
        let def_b64 = base64::engine::general_purpose::STANDARD.encode("uint32 x\n");
        let data_json = serde_json::json!({
            "maps": {
                "100": { "C_FOO": 1, "S_BAR": 2 },
                "200": { "C_FOO": 9 }
            },
            "deprecated": {},
            "protocol": {
                "C_FOO.1.def": def_b64
            }
        });
        fs::write(data.join("data.json"), serde_json::to_vec(&data_json).unwrap()).unwrap();
        fs::write(data.join("opcodes/protocol.100.map"), "S_CUSTOM = 3\nS_BAR = 99\n").unwrap();
        fs::write(data.join("opcodes/protocol.200.map"), "S_OTHER = 4\n").unwrap();
        fs::write(data.join("definitions/S_BAR.1.def"), "uint16 y\n").unwrap();

        let mut full = ProtocolCatalog::load(data, "pc", 100).unwrap();
        full.retain_protocol_version("100");
        let filtered =
            ProtocolCatalog::load_for_protocol(data, "pc", 100, Some("100")).unwrap();

        assert!(filtered.has_opcode_map("100"));
        assert!(!filtered.has_opcode_map("200"));
        assert!(!filtered.has_opcode_map("999"));
        assert_eq!(filtered.bundled_opcode_maps, full.bundled_opcode_maps);
        assert_eq!(filtered.custom_opcode_maps, full.custom_opcode_maps);
        assert_eq!(filtered.merged_opcode_map("100"), full.merged_opcode_map("100"));
        assert_eq!(filtered.message_count(), full.message_count());
        assert_eq!(
            filtered.resolve_definition("C_FOO", Some(1)).unwrap().raw_source,
            full.resolve_definition("C_FOO", Some(1)).unwrap().raw_source
        );
        assert_eq!(
            filtered.resolve_definition("S_BAR", Some(1)).unwrap().raw_source,
            full.resolve_definition("S_BAR", Some(1)).unwrap().raw_source
        );
    }
}

fn compute_deprecation_flags(
    deprecation_data: &HashMap<Cow<'_, str>, HashMap<Cow<'_, str>, RawDeprecationEntry>>,
    name: &str,
    version: u32,
    major_patch_version: u32,
) -> (bool, bool) {
    let mut readable = true;
    let mut writeable = true;
    let ver_str = version.to_string();
    if let Some(entry) = deprecation_data
        .get(name)
        .and_then(|m| m.get(ver_str.as_str()))
    {
        let min = entry.min.unwrap_or(0);
        let max = entry.max.unwrap_or(0);
        if (min == 0 || min > major_patch_version) && (max == 0 || max < major_patch_version) {
            writeable = false;
            readable = entry.readable.unwrap_or(false);
        }
    }
    (readable, writeable)
}
