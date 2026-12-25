use crate::codec::{
    build_system_message, compile_def_str, parse_system_message, CompiledDefinition, FieldValue, Name,
    FlatLayout, FlatReader, ParsedSystemMessage,
};
use crate::crypto::{PacketIntegrity, PaddingTable};
pub use crate::hooks::{CowHookOutcome, EventMetadata, HookFilter, HookOptions, ParsedHookOutcome, RawHookOutcome};
use crate::protocol::ProtocolCatalog;
use anyhow::{anyhow, bail, Result};
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;


pub struct PacketView<'a> {
    bytes: &'a [u8],
    shared_bytes: &'a mut Option<Arc<[u8]>>,
    version: u32,
    code: u16,
    compiled: &'a Arc<CompiledDefinition>,
    flat: Option<&'a FlatLayout>,
    defs_gen: u64,
    parsed_cache: &'a mut ParsedCache,
}
impl<'a> PacketView<'a> {
    #[inline]
    pub fn bytes(&self) -> &'a [u8] {
        self.bytes
    }
    #[inline]
    pub fn shared_bytes(&mut self) -> Arc<[u8]> {
        if let Some(shared) = self.shared_bytes {
            return Arc::clone(shared);
        }
        let shared: Arc<[u8]> = Arc::from(self.bytes);
        *self.shared_bytes = Some(Arc::clone(&shared));
        shared
    }
    #[inline]
    pub fn version(&self) -> u32 {
        self.version
    }
    #[inline]
    pub fn compiled(&self, dispatch: &Dispatch) -> Option<Arc<CompiledDefinition>> {
        (dispatch.defs_generation == self.defs_gen).then(|| Arc::clone(self.compiled))
    }
    #[inline]
    pub fn flat_layout(&self) -> Option<&'a FlatLayout> {
        self.flat
    }
    #[inline]
    pub fn flat(&self) -> Option<FlatReader<'a>> {
        self.flat?.reader(self.bytes)
    }
    pub fn parsed(&mut self, dispatch: &mut Dispatch) -> Result<&BTreeMap<Name, FieldValue>> {
        let pos = match self.parsed_cache.find(self.version) {
            Some(pos) => pos,
            None => {
                let parsed = if dispatch.defs_generation == self.defs_gen {
                    self.compiled.parse(self.bytes)?
                } else {
                    let name = dispatch
                        .code_to_name
                        .get(&self.code)
                        .cloned()
                        .ok_or_else(|| anyhow!("Unmapped opcode {}", self.code))?;
                    dispatch.parse_packet(&name, Some(self.version), self.bytes)?
                };
                self.parsed_cache.insert((self.version, parsed))
            }
        };
        Ok(self.parsed_cache.get(pos))
    }
}

#[derive(Clone)]
pub enum HookKind {
    Event(Arc<dyn Fn(&mut Dispatch, &EventMetadata) -> Option<bool> + Send + Sync>),
    Raw(
        Arc<
            dyn Fn(&mut Dispatch, u16, &[u8], bool, bool, &EventMetadata) -> RawHookOutcome
                + Send
                + Sync,
        >,
    ),
    Parsed {
        version: u32,
        compiled: Arc<CompiledDefinition>,
        defs_gen: u64,
        callback: Arc<
            dyn Fn(
                    &mut Dispatch,
                    &mut BTreeMap<Name, FieldValue>,
                    bool,
                    &EventMetadata,
                ) -> ParsedHookOutcome
                + Send
                + Sync,
        >,
    },
    ParsedReadOnly {
        version: u32,
        compiled: Arc<CompiledDefinition>,
        defs_gen: u64,
        callback: Arc<
            dyn Fn(
                    &mut Dispatch,
                    &BTreeMap<Name, FieldValue>,
                    bool,
                    &EventMetadata,
                ) -> Option<bool>
                + Send
                + Sync,
        >,
    },
    ParsedCow {
        version: u32,
        compiled: Arc<CompiledDefinition>,
        defs_gen: u64,
        callback: Arc<
            dyn Fn(
                    &mut Dispatch,
                    &BTreeMap<Name, FieldValue>,
                    bool,
                    &EventMetadata,
                ) -> CowHookOutcome
                + Send
                + Sync,
        >,
    },
    LazyReadOnly {
        version: u32,
        compiled: Arc<CompiledDefinition>,
        defs_gen: u64,
        callback: Arc<
            dyn Fn(&mut Dispatch, &mut PacketView<'_>, bool, &EventMetadata) -> Option<bool>
                + Send
                + Sync,
        >,
    },
    LazyCow {
        version: u32,
        compiled: Arc<CompiledDefinition>,
        defs_gen: u64,
        callback: Arc<
            dyn Fn(&mut Dispatch, &mut PacketView<'_>, bool, &EventMetadata) -> CowHookOutcome
                + Send
                + Sync,
        >,
    },
}

#[derive(Clone)]
pub struct HookEntry {
    pub id: u64,
    pub module_name: Arc<str>,
    pub code: Option<u16>, // None = "*"
    pub order: f64,
    pub filter: HookFilter,
    pub once: bool,
    pub kind: HookKind,
}

#[derive(Clone)]
struct HookGroup {
    order: f64,
    hooks: Arc<Vec<HookEntry>>,
}
type HookGroups = Vec<HookGroup>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EmittedPacket {
    pub outgoing: bool, // true = toServer, false = toClient
    pub fake: bool,
    pub opcode: u16,
    pub data: Vec<u8>,
}

struct OpcodeBits(Box<[u64; 1024]>);

impl OpcodeBits {
    fn new() -> Self { Self(Box::new([0; 1024])) }
    fn set(&mut self, code: u16, present: bool) {
        let word = &mut self.0[usize::from(code >> 6)];
        let mask = 1 << (code & 63);
        if present { *word |= mask } else { *word &= !mask }
    }
    fn contains(&self, code: u16) -> bool {
        self.0[usize::from(code >> 6)] & (1 << (code & 63)) != 0
    }
}

type ParsedPacket = (u32, BTreeMap<Name, FieldValue>);
#[derive(Default)]
struct ParsedCache {
    first: Option<ParsedPacket>,
    rest: Vec<ParsedPacket>,
}
impl ParsedCache {
    fn find(&self, version: u32) -> Option<usize> {
        self.first.iter().chain(&self.rest).position(|p| p.0 == version)
    }
    fn insert(&mut self, packet: ParsedPacket) -> usize {
        if self.first.is_none() { self.first = Some(packet); 0 }
        else { self.rest.push(packet); self.rest.len() }
    }
    fn get(&self, pos: usize) -> &BTreeMap<Name, FieldValue> {
        if pos == 0 { &self.first.as_ref().unwrap().1 } else { &self.rest[pos-1].1 }
    }
    fn take(&mut self, pos: usize) -> BTreeMap<Name, FieldValue> {
        if pos == 0 { std::mem::replace(&mut self.first, self.rest.pop()).unwrap().1 }
        else { self.rest.swap_remove(pos-1).1 }
    }
    fn clear(&mut self) { self.first = None; self.rest.clear(); }
}

/// Zero-dependency fast hasher optimized for `u16` opcode keys.
#[derive(Clone, Copy, Default)]
pub struct FastU16BuildHasher;

impl std::hash::BuildHasher for FastU16BuildHasher {
    type Hasher = FastU16Hasher;
    #[inline]
    fn build_hasher(&self) -> Self::Hasher {
        FastU16Hasher(0)
    }
}

pub struct FastU16Hasher(u64);

impl std::hash::Hasher for FastU16Hasher {
    #[inline]
    fn write(&mut self, bytes: &[u8]) {
        let mut h = self.0;
        for &b in bytes {
            h = (h.rotate_left(5) ^ u64::from(b)).wrapping_mul(0x517C_C1B7_2722_0A95);
        }
        self.0 = h;
    }
    #[inline]
    fn write_u16(&mut self, i: u16) {
        self.0 = u64::from(i).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    }
    #[inline]
    fn finish(&self) -> u64 {
        self.0
    }
}

/// Native Rust `Dispatch` hook and packet engine matching `tera-network-proxy/lib/connection/dispatch.js`.
pub struct Dispatch {
    pub protocol_version: u32,
    pub major_patch_version: u32,
    pub minor_patch_version: u32,
    pub platform: String,
    pub check_integrity: bool,
    catalog: Arc<ProtocolCatalog>,
    padding_table: Arc<PaddingTable>,
    name_to_code: HashMap<Arc<str>, u16>,
    code_to_name: HashMap<u16, Arc<str>, FastU16BuildHasher>,
    code_latest_version: HashMap<u16, u32, FastU16BuildHasher>,
    login_account_info_code: Option<u16>,
    padded_opcodes: OpcodeBits,
    hook_presence: OpcodeBits,
    sysmsg_name_to_code: BTreeMap<String, u16>,
    sysmsg_code_to_name: BTreeMap<u16, String>,
    compiled_defs: HashMap<String, Vec<(u32, Arc<CompiledDefinition>)>>,
    dynamic_defs: BTreeMap<String,BTreeMap<u32,Arc<CompiledDefinition>>>,
    dynamic_sources:BTreeMap<(String,u32),String>,
    defs_generation: u64,
    next_hook_id: u64,
    global_hooks: HookGroups,
    code_hooks: HashMap<u16, HookGroups, FastU16BuildHasher>,
    pub client_packet_write_count: u32,
    pub client_packet_read_count: u32,
    pub emitted_packets: Vec<EmittedPacket>,
    emitted_bytes: usize,
    pub hook_errors: Vec<String>,
    pub hook_error_seq: u64,
    integrity: Option<PacketIntegrity>,
    dispatch_depth: usize,
    packet_epoch: u64,
    first: Option<(u16, First)>,
}

/// See [`Dispatch::set_first`].
pub type First = Arc<dyn Fn(&mut Dispatch, &[u8]) + Send + Sync>;

static GLOBAL_PACKET_EPOCH: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

#[inline]
fn next_global_packet_epoch() -> u64 {
    let next = GLOBAL_PACKET_EPOCH.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    if next == 0 {
        GLOBAL_PACKET_EPOCH.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    } else {
        next
    }
}

impl Dispatch {
    pub fn has_packet_padding(&self, name: &str) -> bool {
        self.padding_table.has_padding(self.protocol_version, name)
    }
    pub fn definition_writeable(&self, name: &str, version: u32) -> Result<bool> {
        if self.dynamic_defs.get(name).is_some_and(|versions| versions.contains_key(&version)) { return Ok(true); }
        Ok(self.catalog.resolve_meta(name, Some(version))?.writeable)
    }
    fn latest_version_for(&self, name: &str) -> Option<u32> {
        let base = self
            .catalog
            .resolve_meta(name, None)
            .ok()
            .map(|meta| meta.version);
        let dynamic = self
            .dynamic_defs
            .get(name)
            .and_then(|versions| versions.last_key_value())
            .map(|(version, _)| *version);
        base.into_iter().chain(dynamic).max()
    }
    /// Zero-allocation metadata lookup for loggers on the packet hot path.
    #[inline]
    pub fn resolve_message_ref(&self, code: u16) -> Option<(&Arc<str>, u32)> {
        let name = self.code_to_name.get(&code)?;
        let version = *self.code_latest_version.get(&code)?;
        Some((name, version))
    }
    /// Metadata resolution does not compile or parse the packet. Loggers must
    /// retain a known name/version even when its payload/definition is broken.
    pub fn resolve_message(&self, code: u16) -> Result<(String, u32)> {
        match self.resolve_message_ref(code) {
            Some((name, version)) => Ok((name.to_string(), version)),
            None => match self.code_to_name.get(&code) {
                Some(name) => Err(anyhow!("No definition for {name}")),
                None => Err(anyhow!("Unmapped opcode {code}")),
            },
        }
    }
    pub fn definition_source(&self,name:&str,version:u32)->Result<String>{if let Some(source)=self.dynamic_sources.get(&(name.into(),version)){return Ok(source.clone());}Ok(self.catalog.resolve_definition(name,Some(version))?.raw_source.clone())}
    pub fn definition_readable(&self,name:&str,version:u32)->Result<bool>{if self.dynamic_defs.get(name).is_some_and(|versions|versions.contains_key(&version)){return Ok(true);}Ok(self.catalog.resolve_meta(name,Some(version))?.readable)}
    pub fn named_map(&self,kind:&str)->BTreeMap<String,u16>{match kind{"protocol"=>self.name_to_code.iter().map(|(name,&code)|(name.to_string(),code)).collect(),"sysmsg"=>self.sysmsg_name_to_code.clone(),_=>BTreeMap::new()}}
    pub fn new(
        catalog: Arc<ProtocolCatalog>,
        padding_table: Arc<PaddingTable>,
        protocol_version: u32,
        major_patch_version: u32,
        minor_patch_version: u32,
        platform: impl Into<String>,
        check_integrity: bool,
    ) -> Self {
        let ver_str = protocol_version.to_string();
        let name_to_code: HashMap<Arc<str>, u16> = catalog.merged_opcode_map(&ver_str).into_iter().map(|(name,code)| (name.into(),code)).collect();
        let mut code_to_name = HashMap::with_capacity_and_hasher(name_to_code.len(), FastU16BuildHasher);
        let mut code_latest_version = HashMap::with_capacity_and_hasher(name_to_code.len(), FastU16BuildHasher);
        let mut login_account_info_code = None;
        let mut padded_opcodes = OpcodeBits::new();
        for (name, &code) in &name_to_code {
            if name.as_ref() == "S_LOGIN_ACCOUNT_INFO" {
                login_account_info_code = Some(code);
            }
            if padding_table.has_padding(protocol_version, name) {
                padded_opcodes.set(code,true);
            }
            if let Ok(meta) = catalog.resolve_meta(name, None) {
                code_latest_version.insert(code, meta.version);
            }
            code_to_name.insert(code, name.clone());
        }

        Self {
            protocol_version,
            major_patch_version,
            minor_patch_version,
            platform: platform.into(),
            check_integrity,
            catalog,
            padding_table,
            name_to_code,
            code_to_name,
            code_latest_version,
            login_account_info_code,
            padded_opcodes,
            hook_presence: OpcodeBits::new(),
            sysmsg_name_to_code: BTreeMap::new(),
            sysmsg_code_to_name: BTreeMap::new(),
            compiled_defs: HashMap::new(),
            dynamic_defs:BTreeMap::new(),
            dynamic_sources:BTreeMap::new(),
            defs_generation: 0,
            next_hook_id: 1,
            global_hooks: Vec::new(),
            code_hooks: HashMap::with_hasher(FastU16BuildHasher),
            client_packet_write_count: 0,
            client_packet_read_count: 0,
            emitted_packets: Vec::new(),
            emitted_bytes: 0,
            hook_errors: Vec::new(),
            hook_error_seq: 0,
            integrity: (check_integrity && (92..100).contains(&major_patch_version))
                .then(|| PacketIntegrity::new(None)),
            dispatch_depth: 0,
            packet_epoch: 0,
            first: None,
        }
    }

    #[inline]
    pub fn current_packet_epoch(&self) -> u64 {
        self.packet_epoch
    }

    pub fn drain_emitted_packets(&mut self) -> Vec<EmittedPacket> {
        self.emitted_bytes = 0;
        std::mem::take(&mut self.emitted_packets)
    }

    pub fn add_opcode(&mut self, name: impl Into<String>, code: u16) {
        let name = name.into();
        if name == "S_LOGIN_ACCOUNT_INFO" {
            self.login_account_info_code = Some(code);
        }
        if self.padding_table.has_padding(self.protocol_version, &name) {
            self.padded_opcodes.set(code,true);
        } else {
            self.padded_opcodes.set(code,false);
        }
        let latest_version = self.latest_version_for(&name);
        let name: Arc<str> = name.into();
        if let Some(version) = latest_version {
            self.code_latest_version.insert(code, version);
        } else {
            self.code_latest_version.remove(&code);
        }
        let renamed = self.code_to_name.insert(code, name.clone()).is_some_and(|old| old != name);
        self.name_to_code.insert(name, code);
        if renamed && self.code_hooks.contains_key(&code) {
            self.definitions_changed();
        }
    }

    pub fn set_sysmsg_map(&mut self, map: BTreeMap<String, u16>) {
        self.sysmsg_code_to_name.clear();
        for (k, &v) in &map {
            self.sysmsg_code_to_name.insert(v, k.clone());
        }
        self.sysmsg_name_to_code = map;
    }

    pub fn opcode_for_name(&self, name: &str) -> Option<u16> {
        self.name_to_code.get(name).copied()
    }

    pub fn name_for_opcode(&self, code: u16) -> Option<&str> {
        self.code_to_name.get(&code).map(|s| s.as_ref())
    }

    pub fn get_compiled_definition(
        &mut self,
        name: &str,
        version: Option<u32>,
    ) -> Result<(u32, Arc<CompiledDefinition>)> {
        let cached = |ver: u32| {
            self.compiled_defs
                .get(name)?
                .iter()
                .find(|(v, _)| *v == ver)
                .map(|(_, def)| (ver, Arc::clone(def)))
        };
        let dynamic = self.dynamic_defs.get(name);
        let def = if let Some(ver) = version {
            // The catalog is immutable. Session overrides always take priority,
            // but a warm explicit version needs no second catalog lookup.
            if let Some(def) = dynamic.and_then(|defs| defs.get(&ver)) {
                return Ok((ver, Arc::clone(def)));
            }
            if let Some(hit) = cached(ver) {
                return Ok(hit);
            }
            self.catalog.resolve_definition(name, Some(ver))?
        } else {
            // A cached older version must never shadow a newer base or override.
            let base = self.catalog.resolve_meta(name, None);
            if let Some((&ver, def)) = dynamic.and_then(|defs| defs.last_key_value()) {
                if base.as_ref().map_or(true, |base| ver >= base.version) {
                    return Ok((ver, Arc::clone(def)));
                }
            }
            let meta = base?;
            if let Some(hit) = cached(meta.version) {
                return Ok(hit);
            }
            self.catalog.resolve_definition(name, Some(meta.version))?
        };
        let ver = def.version;

        let has_padding =
            self.check_integrity && self.padding_table.has_padding(self.protocol_version, name);
        let compiled = if def.name == "C_CHANGE_EQUIP_PRESET" && def.version == 1 {
            CompiledDefinition::ChangeEquipPreset1 { has_padding }
        } else {
            compile_def_str(&def.raw_source, has_padding)?
        };
        let arc = Arc::new(compiled);
        self.compiled_defs
            .entry(name.to_owned())
            .or_default()
            .push((ver, Arc::clone(&arc)));
        Ok((ver, arc))
    }

    /// Add declarative protocol text for this session, without mutating the
    /// shared catalog or evaluating executable definition code.
    pub fn add_definition(&mut self,name:&str,version:u32,source:&str,overwrite:bool)->Result<bool>{
        anyhow::ensure!(!name.is_empty()&&name.chars().all(|character|character.is_ascii_alphanumeric()||character=='_'),"Invalid protocol definition name");
        let existing=self.dynamic_defs.get(name).is_some_and(|versions|versions.contains_key(&version))||self.catalog.resolve_meta(name,Some(version)).is_ok();
        if existing&&!overwrite{return Ok(false);}
        let padding=self.check_integrity&&self.padding_table.has_padding(self.protocol_version,name);
        let compiled=Arc::new(compile_def_str(source,padding)?);
        self.dynamic_defs.entry(name.into()).or_default().insert(version,compiled);self.dynamic_sources.insert((name.into(),version),source.into());if let Some(versions)=self.compiled_defs.get_mut(name){versions.retain(|(v,_)|*v!=version);}if let Some(&code)=self.name_to_code.get(name){if let Some(latest)=self.latest_version_for(name){self.code_latest_version.insert(code,latest);}}self.definitions_changed();Ok(true)
    }
    /// Hooks whose definition is still the one in use stay as quick as they were; the
    /// others look theirs up for every packet from now on.
    fn definitions_changed(&mut self) {
        let old = self.defs_generation;
        self.defs_generation = old.wrapping_add(1);
        for (code, groups) in &mut self.code_hooks {
            let Some(name) = self.code_to_name.get(code).map(Arc::as_ref) else { continue };
            let changed = self.dynamic_defs.get(name);
            let known = self.compiled_defs.get(name);
            let in_use = |version: u32, compiled: &Arc<CompiledDefinition>| {
                changed
                    .and_then(|versions| versions.get(&version))
                    .or_else(|| known?.iter().find(|(v, _)| *v == version).map(|(_, def)| def))
                    .is_some_and(|def| Arc::ptr_eq(def, compiled))
            };
            for group in groups {
                for hook in Arc::make_mut(&mut group.hooks) {
                    if let HookKind::Parsed { version, compiled, defs_gen, .. }
                    | HookKind::ParsedReadOnly { version, compiled, defs_gen, .. }
                    | HookKind::ParsedCow { version, compiled, defs_gen, .. }
                    | HookKind::LazyReadOnly { version, compiled, defs_gen, .. }
                    | HookKind::LazyCow { version, compiled, defs_gen, .. } = &mut hook.kind
                    {
                        if *defs_gen == old && in_use(*version, compiled) {
                            *defs_gen = self.defs_generation;
                        }
                    }
                }
            }
        }
    }

    pub fn parse_packet(
        &mut self,
        name: &str,
        version: Option<u32>,
        buf: &[u8],
    ) -> Result<BTreeMap<Name, FieldValue>> {
        let (_, compiled) = self.get_compiled_definition(name, version)?;
        compiled.parse(buf)
    }

    pub fn write_packet_bytes(
        &mut self,
        name: &str,
        version: Option<u32>,
        data: &BTreeMap<Name, FieldValue>,
    ) -> Result<Vec<u8>> {
        let code = self
            .opcode_for_name(name)
            .ok_or_else(|| anyhow!("Opcode not mapped for message {}", name))?;
        let (_, compiled) = self.get_compiled_definition(name, version)?;
        compiled.write(code, data)
    }

    pub fn parse_system_message(&self, message: &str) -> Result<ParsedSystemMessage> {
        parse_system_message(message, &self.sysmsg_code_to_name)
    }

    pub fn build_system_message(
        &self,
        id: &str,
        tokens: &BTreeMap<String, String>,
    ) -> Result<String> {
        build_system_message(id, tokens, &self.sysmsg_name_to_code)
    }

    fn insert_ordered(list: &mut HookGroups, entry: HookEntry) {
        let pos = list.partition_point(|group| group.order < entry.order);
        if let Some(group) = list.get_mut(pos).filter(|group| group.order == entry.order) {
            Arc::make_mut(&mut group.hooks).push(entry);
        } else {
            list.insert(
                pos,
                HookGroup {
                    order: entry.order,
                    hooks: Arc::new(vec![entry]),
                },
            );
        }
    }

    pub fn hook_event<F>(
        &mut self,
        module_name: impl Into<String>,
        name: &str,
        opts: HookOptions,
        cb: F,
    ) -> Result<u64>
    where
        F: Fn(&mut Dispatch, &EventMetadata) -> Option<bool> + Send + Sync + 'static,
    {
        let code = if name == "*" {
            None
        } else {
            Some(
                self.opcode_for_name(name)
                    .ok_or_else(|| anyhow!("Unmapped opcode \"{}\"", name))?,
            )
        };
        let id = self.next_hook_id;
        self.next_hook_id += 1;
        let entry = HookEntry {
            id,
            module_name: Arc::from(module_name.into()),
            code,
            order: opts.order,
            filter: opts.filter,
            once: opts.once,
            kind: HookKind::Event(Arc::new(cb)),
        };
        if let Some(c) = code {
            self.hook_presence.set(c,true);
            Self::insert_ordered(self.code_hooks.entry(c).or_default(), entry);
        } else {
            Self::insert_ordered(&mut self.global_hooks, entry);
        }
        Ok(id)
    }

    pub fn hook_raw<F>(
        &mut self,
        module_name: impl Into<String>,
        name: &str,
        opts: HookOptions,
        cb: F,
    ) -> Result<u64>
    where
        F: Fn(&mut Dispatch, u16, &[u8], bool, bool, &EventMetadata) -> RawHookOutcome
            + Send
            + Sync
            + 'static,
    {
        let code = if name == "*" {
            None
        } else {
            Some(
                self.opcode_for_name(name)
                    .ok_or_else(|| anyhow!("Unmapped opcode \"{}\"", name))?,
            )
        };
        let id = self.next_hook_id;
        self.next_hook_id += 1;
        let entry = HookEntry {
            id,
            module_name: Arc::from(module_name.into()),
            code,
            order: opts.order,
            filter: opts.filter,
            once: opts.once,
            kind: HookKind::Raw(Arc::new(cb)),
        };
        if let Some(c) = code {
            self.hook_presence.set(c,true);
            Self::insert_ordered(self.code_hooks.entry(c).or_default(), entry);
        } else {
            Self::insert_ordered(&mut self.global_hooks, entry);
        }
        Ok(id)
    }

    pub fn hook_parsed<F>(
        &mut self,
        module_name: impl Into<String>,
        name: &str,
        version: Option<u32>,
        opts: HookOptions,
        cb: F,
    ) -> Result<u64>
    where
        F: Fn(
                &mut Dispatch,
                &mut BTreeMap<Name, FieldValue>,
                bool,
                &EventMetadata,
            ) -> ParsedHookOutcome
            + Send
            + Sync
            + 'static,
    {
        if name == "*" {
            bail!("Global hook ('*') must use raw or event mode");
        }
        let code = self
            .opcode_for_name(name)
            .ok_or_else(|| anyhow!("Unmapped opcode \"{}\"", name))?;
        let (resolved_ver, compiled) = self.get_compiled_definition(name, version)?;

        let id = self.next_hook_id;
        self.next_hook_id += 1;
        let entry = HookEntry {
            id,
            module_name: Arc::from(module_name.into()),
            code: Some(code),
            order: opts.order,
            filter: opts.filter,
            once: opts.once,
            kind: HookKind::Parsed {
                version: resolved_ver,
                compiled,
                defs_gen: self.defs_generation,
                callback: Arc::new(cb),
            },
        };
        self.hook_presence.set(code,true);
        Self::insert_ordered(self.code_hooks.entry(code).or_default(), entry);
        Ok(id)
    }

    pub fn hook_parsed_readonly<F>(
        &mut self,
        module_name: impl Into<String>,
        name: &str,
        version: Option<u32>,
        opts: HookOptions,
        cb: F,
    ) -> Result<u64>
    where
        F: Fn(&mut Dispatch, &BTreeMap<Name, FieldValue>, bool, &EventMetadata) -> Option<bool>
            + Send
            + Sync
            + 'static,
    {
        if name == "*" {
            bail!("Global hook ('*') must use raw or event mode");
        }
        let code = self
            .opcode_for_name(name)
            .ok_or_else(|| anyhow!("Unmapped opcode \"{}\"", name))?;
        let (resolved_ver, compiled) = self.get_compiled_definition(name, version)?;

        let id = self.next_hook_id;
        self.next_hook_id += 1;
        let entry = HookEntry {
            id,
            module_name: Arc::from(module_name.into()),
            code: Some(code),
            order: opts.order,
            filter: opts.filter,
            once: opts.once,
            kind: HookKind::ParsedReadOnly {
                version: resolved_ver,
                compiled,
                defs_gen: self.defs_generation,
                callback: Arc::new(cb),
            },
        };
        self.hook_presence.set(code,true);
        Self::insert_ordered(self.code_hooks.entry(code).or_default(), entry);
        Ok(id)
    }

    pub fn flat_layout(
        &mut self,
        name: &str,
        version: Option<u32>,
    ) -> Result<Option<Arc<FlatLayout>>> {
        let (_, compiled) = self.get_compiled_definition(name, version)?;
        Ok(compiled.flat_layout().cloned())
    }

    pub fn hook_lazy_readonly<F>(
        &mut self,
        module_name: impl Into<String>,
        name: &str,
        version: Option<u32>,
        opts: HookOptions,
        cb: F,
    ) -> Result<u64>
    where
        F: Fn(&mut Dispatch, &mut PacketView<'_>, bool, &EventMetadata) -> Option<bool>
            + Send
            + Sync
            + 'static,
    {
        if name == "*" {
            bail!("Global hook ('*') must use raw or event mode");
        }
        let code = self
            .opcode_for_name(name)
            .ok_or_else(|| anyhow!("Unmapped opcode \"{}\"", name))?;
        let (resolved_ver, compiled) = self.get_compiled_definition(name, version)?;
        let id = self.next_hook_id;
        self.next_hook_id += 1;
        let entry = HookEntry {
            id,
            module_name: Arc::from(module_name.into()),
            code: Some(code),
            order: opts.order,
            filter: opts.filter,
            once: opts.once,
            kind: HookKind::LazyReadOnly {
                version: resolved_ver,
                compiled,
                defs_gen: self.defs_generation,
                callback: Arc::new(cb),
            },
        };
        self.hook_presence.set(code, true);
        Self::insert_ordered(self.code_hooks.entry(code).or_default(), entry);
        Ok(id)
    }

    pub fn hook_lazy_cow<F>(
        &mut self,
        module_name: impl Into<String>,
        name: &str,
        version: Option<u32>,
        opts: HookOptions,
        cb: F,
    ) -> Result<u64>
    where
        F: Fn(&mut Dispatch, &mut PacketView<'_>, bool, &EventMetadata) -> CowHookOutcome
            + Send
            + Sync
            + 'static,
    {
        if name == "*" {
            bail!("Global hook ('*') must use raw or event mode");
        }
        let code = self
            .opcode_for_name(name)
            .ok_or_else(|| anyhow!("Unmapped opcode \"{}\"", name))?;
        let (resolved_ver, compiled) = self.get_compiled_definition(name, version)?;
        let id = self.next_hook_id;
        self.next_hook_id += 1;
        let entry = HookEntry {
            id,
            module_name: Arc::from(module_name.into()),
            code: Some(code),
            order: opts.order,
            filter: opts.filter,
            once: opts.once,
            kind: HookKind::LazyCow {
                version: resolved_ver,
                compiled,
                defs_gen: self.defs_generation,
                callback: Arc::new(cb),
            },
        };
        self.hook_presence.set(code, true);
        Self::insert_ordered(self.code_hooks.entry(code).or_default(), entry);
        Ok(id)
    }

    pub fn hook_parsed_cow<F>(
        &mut self,
        module_name: impl Into<String>,
        name: &str,
        version: Option<u32>,
        opts: HookOptions,
        cb: F,
    ) -> Result<u64>
    where
        F: Fn(&mut Dispatch, &BTreeMap<Name, FieldValue>, bool, &EventMetadata) -> CowHookOutcome
            + Send
            + Sync
            + 'static,
    {
        if name == "*" {
            bail!("Global hook ('*') must use raw or event mode");
        }
        let code = self
            .opcode_for_name(name)
            .ok_or_else(|| anyhow!("Unmapped opcode \"{}\"", name))?;
        let (resolved_ver, compiled) = self.get_compiled_definition(name, version)?;

        let id = self.next_hook_id;
        self.next_hook_id += 1;
        let entry = HookEntry {
            id,
            module_name: Arc::from(module_name.into()),
            code: Some(code),
            order: opts.order,
            filter: opts.filter,
            once: opts.once,
            kind: HookKind::ParsedCow {
                version: resolved_ver,
                compiled,
                defs_gen: self.defs_generation,
                callback: Arc::new(cb),
            },
        };
        self.hook_presence.set(code,true);
        Self::insert_ordered(self.code_hooks.entry(code).or_default(), entry);
        Ok(id)
    }

    pub fn unhook(&mut self, id: u64) -> bool {
        let mut removed = false;
        for group in self
            .global_hooks
            .iter_mut()
            .chain(self.code_hooks.values_mut().flatten())
        {
            if group.hooks.iter().any(|hook| hook.id == id) {
                let retained: Vec<HookEntry> = group
                    .hooks
                    .iter()
                    .filter(|hook| hook.id != id)
                    .cloned()
                    .collect();
                // JS assigns a new group.hooks array. An already-running
                // yield* retains its original array until that group ends.
                group.hooks = Arc::new(retained);
                removed = true;
                break;
            }
        }
        if removed {
            self.global_hooks.retain(|g| !g.hooks.is_empty());
            self.code_hooks.retain(|code, groups| {
                groups.retain(|g| !g.hooks.is_empty());
                self.hook_presence.set(*code,!groups.is_empty());
                !groups.is_empty()
            });
        }
        removed
    }

    pub fn unhook_module(&mut self, module_name: &str) {
        let mut changed = false;
        for group in self
            .global_hooks
            .iter_mut()
            .chain(self.code_hooks.values_mut().flatten())
        {
            if group
                .hooks
                .iter()
                .any(|hook| hook.module_name.as_ref() == module_name)
            {
                let retained: Vec<HookEntry> = group
                    .hooks
                    .iter()
                    .filter(|hook| hook.module_name.as_ref() != module_name)
                    .cloned()
                    .collect();
                group.hooks = Arc::new(retained);
                changed = true;
            }
        }
        if changed {
            self.global_hooks.retain(|g| !g.hooks.is_empty());
            self.code_hooks.retain(|code, groups| {
                groups.retain(|g| !g.hooks.is_empty());
                self.hook_presence.set(*code,!groups.is_empty());
                !groups.is_empty()
            });
        }
    }

    /// Runs `callback` each time the server sends this packet, before any hook sees it. Hooks
    /// added or removed there count for this packet already. There can be one at a time.
    pub fn set_first(&mut self, name: &str, callback: First) -> Result<()> {
        let code = self
            .opcode_for_name(name)
            .ok_or_else(|| anyhow!("Unmapped message {name}"))?;
        self.first = Some((code, callback));
        Ok(())
    }
    pub fn clear_first(&mut self) {
        self.first = None;
    }

    pub fn reset(&mut self) {
        self.clear_first();
        self.global_hooks.clear();
        self.code_hooks.clear();
        self.hook_presence.0.fill(0);
        self.emitted_packets.clear();
        self.emitted_bytes = 0;
        self.hook_errors.clear();
        self.hook_error_seq = self.hook_error_seq.wrapping_add(1);
        self.client_packet_write_count = 0;
        self.client_packet_read_count = 0;
    }

    /// Sends a fake packet through the dispatch pipeline (`outgoing = true` -> toServer, `false` -> toClient),
    /// matching `Dispatch.prototype.write` in `dispatch.js` (including synchronous re-entrancy).
    pub fn write_message(
        &mut self,
        outgoing: bool,
        name: &str,
        version: Option<u32>,
        data: &BTreeMap<Name, FieldValue>,
    ) -> Result<bool> {
        let raw = self.write_packet_bytes(name, version, data)?;
        self.write_raw_packet(outgoing, raw)
    }

    pub fn write_raw_packet(&mut self, outgoing: bool, packet: Vec<u8>) -> Result<bool> {
        let final_bytes = self.handle(packet, !outgoing, true)?;
        let Some(mut out_bytes) = final_bytes else {
            return Ok(false);
        };
        if out_bytes.len() < 4 {
            bail!("Packet too short (< 4 bytes)");
        }
        anyhow::ensure!(
            out_bytes.len() <= u16::MAX as usize,
            "Generated packet exceeds frame limit"
        );
        if self.emitted_packets.is_empty() {
            self.emitted_bytes = 0;
        }
        anyhow::ensure!(
            self.emitted_bytes + out_bytes.len() <= 16 * 1024 * 1024,
            "Generated packet queue exceeds buffer limit"
        );
        let code = u16::from_le_bytes([out_bytes[2], out_bytes[3]]);

        if outgoing && self.check_integrity {
            if self.padded_opcodes.contains(code) {
                if let Some(integrity) = &mut self.integrity {
                    integrity.apply(&mut out_bytes, code);
                }
            }
            self.client_packet_write_count = self.client_packet_write_count.wrapping_add(1);
        }

        self.emitted_bytes += out_bytes.len();
        self.emitted_packets.push(EmittedPacket {
            outgoing,
            fake: true,
            opcode: code,
            data: out_bytes,
        });
        Ok(true)
    }

    /// Processes a packet through all matching global and opcode hooks in ascending `order`,
    /// supporting synchronous nested `write_message`/`write_raw_packet` calls and `once` hooks.
    pub fn handle(&mut self, data: Vec<u8>, incoming: bool, fake: bool) -> Result<Option<Vec<u8>>> {
        anyhow::ensure!(
            self.dispatch_depth < 64,
            "Nested packet dispatch limit exceeded"
        );
        self.dispatch_depth += 1;
        let prev_epoch = self.packet_epoch;
        self.packet_epoch = next_global_packet_epoch();
        let result = self.handle_inner(data, incoming, fake);
        self.packet_epoch = prev_epoch;
        self.dispatch_depth -= 1;
        result
    }

    fn handle_inner(
        &mut self,
        mut data: Vec<u8>,
        incoming: bool,
        fake: bool,
    ) -> Result<Option<Vec<u8>>> {
        if data.len() < 4 {
            return Ok(Some(data));
        }
        let code = u16::from_le_bytes([data[2], data[3]]);

        if incoming
            && self.check_integrity
            && self.major_patch_version >= 100
            && self.login_account_info_code == Some(code)
        {
            let event = self.parse_packet("S_LOGIN_ACCOUNT_INFO", Some(3), &data)?;
            match event.get("antiCheatChecksumSeed") {
                Some(FieldValue::Int32(seed)) => {
                    self.integrity = Some(PacketIntegrity::new_signed(Some(*seed)))
                }
                Some(FieldValue::UInt32(seed)) => {
                    self.integrity = Some(PacketIntegrity::new(Some(*seed)))
                }
                _ => {}
            }
        }

        if incoming && !fake {
            if let Some((_, callback)) = self.first.as_ref().filter(|(first, _)| *first == code) {
                let callback = Arc::clone(callback);
                callback(self, &data);
            }
        }

        if self.global_hooks.is_empty() && !self.hook_presence.contains(code) {
            if !incoming && !fake && self.check_integrity {
                if self.padded_opcodes.contains(code) {
                    if let Some(integrity) = &mut self.integrity {
                        integrity.apply(&mut data, code);
                    }
                }
                self.client_packet_write_count = self.client_packet_write_count.wrapping_add(1);
            }
            return Ok(Some(data));
        }

        let mut modified = false;
        let mut silenced = false;
        let mut parsed_cache = ParsedCache::default();
        let mut wire_shared: Option<Arc<[u8]>> = None;
        // Match the original generator's group prefetch and live array cursors.
        // Shared callbacks allow same-hook re-entry without aliasing FnMut.
        let mut global_index = 1;
        let mut code_index = 1;
        let mut global = self
            .global_hooks
            .first()
            .map(|g| (g.order, Arc::clone(&g.hooks)));
        let mut local = if self.hook_presence.contains(code) { self
            .code_hooks
            .get(&code)
            .and_then(|groups| groups.first())
            .map(|g| (g.order, Arc::clone(&g.hooks))) } else { None };
        while global.is_some() || local.is_some() {
            let use_global = match (&global, &local) {
                (Some((a, _)), Some((b, _))) => *a <= *b,
                (Some(_), None) => true,
                _ => false,
            };
            let hooks = if use_global {
                global.take().unwrap().1
            } else {
                local.take().unwrap().1
            };
            for (index, entry) in hooks.iter().enumerate() {
                if !entry.filter.matches(fake, incoming, modified, silenced) {
                    continue;
                }
                if entry.once {
                    self.unhook(entry.id);
                }
                let meta = EventMetadata {
                    fake,
                    incoming,
                    modified,
                    silenced,
                };
                let result =
                    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| -> Result<()> {
                        match &entry.kind {
                            HookKind::Event(callback) => {
                                if callback(self, &meta) == Some(false) {
                                    silenced = true;
                                }
                            }
                            HookKind::Raw(callback) => {
                                match callback(self, code, &data, incoming, fake, &meta) {
                                    RawHookOutcome::Replaced(bytes) if bytes != data => {
                                        data = bytes;
                                        modified = true;
                                        parsed_cache.clear();
                                        wire_shared = None;
                                        self.packet_epoch = next_global_packet_epoch();
                                    }
                                    RawHookOutcome::Silenced => silenced = true,
                                    RawHookOutcome::Allowed => silenced = false,
                                    _ => {}
                                }
                            }
                            HookKind::ParsedReadOnly {
                                version,
                                compiled,
                                defs_gen,
                                callback,
                            } => {
                                let pos = match parsed_cache.find(*version)
                                {
                                    Some(pos) => pos,
                                    None => {
                                        let parsed = if self.defs_generation == *defs_gen {
                                            compiled.parse(&data)?
                                        } else {
                                            let name = self
                                                .code_to_name
                                                .get(&code)
                                                .cloned()
                                                .ok_or_else(|| anyhow!("Unmapped opcode {}", code))?;
                                            self.parse_packet(&name, Some(*version), &data)?
                                        };
                                        parsed_cache.insert((*version, parsed))
                                    }
                                };
                                if callback(self, parsed_cache.get(pos), fake, &meta) == Some(false)
                                {
                                    silenced = true;
                                }
                            }
                            HookKind::ParsedCow {
                                version,
                                compiled,
                                defs_gen,
                                callback,
                            } => {
                                let pos = match parsed_cache.find(*version)
                                {
                                    Some(pos) => pos,
                                    None => {
                                        let parsed = if self.defs_generation == *defs_gen {
                                            compiled.parse(&data)?
                                        } else {
                                            let name = self
                                                .code_to_name
                                                .get(&code)
                                                .cloned()
                                                .ok_or_else(|| anyhow!("Unmapped opcode {}", code))?;
                                            self.parse_packet(&name, Some(*version), &data)?
                                        };
                                        parsed_cache.insert((*version, parsed))
                                    }
                                };
                                match callback(self, parsed_cache.get(pos), fake, &meta) {
                                    CowHookOutcome::Modified(event) => {
                                        parsed_cache.clear();
                                        wire_shared = None;
                                        self.packet_epoch = next_global_packet_epoch();
                                        data = if self.defs_generation == *defs_gen {
                                            compiled.write(code, &event)?
                                        } else {
                                            let name = self
                                                .code_to_name
                                                .get(&code)
                                                .cloned()
                                                .ok_or_else(|| anyhow!("Unmapped opcode {}", code))?;
                                            self.write_packet_bytes(&name, Some(*version), &event)?
                                        };
                                        modified = true;
                                        silenced = false;
                                    }
                                    CowHookOutcome::Silenced => silenced = true,
                                    CowHookOutcome::Pass => {}
                                }
                            }
                            HookKind::LazyReadOnly {
                                version,
                                compiled,
                                defs_gen,
                                callback,
                            } => {
                                let flat = (self.defs_generation == *defs_gen)
                                    .then(|| compiled.flat_layout().map(Arc::as_ref))
                                    .flatten();
                                let mut view = PacketView {
                                    bytes: &data,
                                    shared_bytes: &mut wire_shared,
                                    version: *version,
                                    code,
                                    compiled,
                                    flat,
                                    defs_gen: *defs_gen,
                                    parsed_cache: &mut parsed_cache,
                                };
                                if callback(self, &mut view, fake, &meta) == Some(false) {
                                    silenced = true;
                                }
                            }
                            HookKind::LazyCow {
                                version,
                                compiled,
                                defs_gen,
                                callback,
                            } => {
                                let flat = (self.defs_generation == *defs_gen)
                                    .then(|| compiled.flat_layout().map(Arc::as_ref))
                                    .flatten();
                                let outcome = {
                                    let mut view = PacketView {
                                        bytes: &data,
                                        shared_bytes: &mut wire_shared,
                                        version: *version,
                                        code,
                                        compiled,
                                        flat,
                                        defs_gen: *defs_gen,
                                        parsed_cache: &mut parsed_cache,
                                    };
                                    callback(self, &mut view, fake, &meta)
                                };
                                match outcome {
                                    CowHookOutcome::Modified(event) => {
                                        parsed_cache.clear();
                                        wire_shared = None;
                                        self.packet_epoch = next_global_packet_epoch();
                                        data = if self.defs_generation == *defs_gen {
                                            compiled.write(code, &event)?
                                        } else {
                                            let name = self
                                                .code_to_name
                                                .get(&code)
                                                .cloned()
                                                .ok_or_else(|| anyhow!("Unmapped opcode {}", code))?;
                                            self.write_packet_bytes(&name, Some(*version), &event)?
                                        };
                                        modified = true;
                                        silenced = false;
                                    }
                                    CowHookOutcome::Silenced => silenced = true,
                                    CowHookOutcome::Pass => {}
                                }
                            }
                            HookKind::Parsed {
                                version,
                                compiled,
                                defs_gen,
                                callback,
                            } => {
                                let next_index = index + 1;
                                let matches_version = |h: &HookEntry| {
                                    matches!(
                                        h.kind,
                                        HookKind::Parsed { version: v, .. }
                                            | HookKind::ParsedReadOnly { version: v, .. }
                                            | HookKind::ParsedCow { version: v, .. }
                                            | HookKind::LazyReadOnly { version: v, .. }
                                            | HookKind::LazyCow { version: v, .. }
                                            if v == *version
                                    )
                                };
                                let shared = hooks
                                    .get(next_index..)
                                    .is_some_and(|rest| rest.iter().any(matches_version))
                                    || self.code_hooks.get(&code).is_some_and(|groups| {
                                        groups.get(code_index..).is_some_and(|rest| {
                                            rest.iter()
                                                .any(|g| g.hooks.iter().any(matches_version))
                                        })
                                    });
                                // Discard mutations unless the callback returns Modified.
                                // Avoid deep-cloning when no later hook shares this version.
                                let cached_pos =
                                    parsed_cache.find(*version);
                                let mut event = if shared {
                                    let pos = match cached_pos {
                                        Some(pos) => pos,
                                        None => {
                                            let parsed = if self.defs_generation == *defs_gen {
                                                compiled.parse(&data)?
                                            } else {
                                                let name = self
                                                    .code_to_name
                                                    .get(&code)
                                                    .cloned()
                                                    .ok_or_else(|| {
                                                        anyhow!("Unmapped opcode {}", code)
                                                    })?;
                                                self.parse_packet(&name, Some(*version), &data)?
                                            };
                                            parsed_cache.insert((*version, parsed))
                                        }
                                    };
                                    parsed_cache.get(pos).clone()
                                } else if let Some(pos) = cached_pos {
                                    parsed_cache.take(pos)
                                } else if self.defs_generation == *defs_gen {
                                    compiled.parse(&data)?
                                } else {
                                    let name = self
                                        .code_to_name
                                        .get(&code)
                                        .cloned()
                                        .ok_or_else(|| anyhow!("Unmapped opcode {}", code))?;
                                    self.parse_packet(&name, Some(*version), &data)?
                                };
                                match callback(self, &mut event, fake, &meta) {
                                    ParsedHookOutcome::Modified => {
                                        parsed_cache.clear();
                                        wire_shared = None;
                                        self.packet_epoch = next_global_packet_epoch();
                                        data = if self.defs_generation == *defs_gen {
                                            compiled.write(code, &event)?
                                        } else {
                                            let name = self
                                                .code_to_name
                                                .get(&code)
                                                .cloned()
                                                .ok_or_else(|| {
                                                    anyhow!("Unmapped opcode {}", code)
                                                })?;
                                            self.write_packet_bytes(&name, Some(*version), &event)?
                                        };
                                        modified = true;
                                        silenced = false;
                                    }
                                    ParsedHookOutcome::Silenced => silenced = true,
                                    ParsedHookOutcome::Pass => {}
                                }
                            }
                        }
                        Ok(())
                    }));
                let failure = match result {
                    Ok(Ok(())) => None,
                    Ok(Err(error)) => Some(format!("{}: {error:#}", entry.module_name)),
                    Err(_) => Some(format!("{}: hook panicked", entry.module_name)),
                };
                if let Some(failure) = failure {
                    if self.hook_errors.len() == 64 {
                        self.hook_errors.remove(0);
                    }
                    self.hook_errors.push(failure);
                    self.hook_error_seq = self.hook_error_seq.wrapping_add(1);
                }
            }
            if use_global {
                global = self
                    .global_hooks
                    .get(global_index)
                    .map(|g| (g.order, Arc::clone(&g.hooks)));
                global_index += 1;
            } else {
                local = self
                    .code_hooks
                    .get(&code)
                    .and_then(|groups| groups.get(code_index))
                    .map(|g| (g.order, Arc::clone(&g.hooks)));
                code_index += 1;
            }
        }
        if silenced {
            return Ok(None);
        }

        if !incoming && !fake && self.check_integrity {
            if self.padded_opcodes.contains(code) {
                if let Some(integrity) = &mut self.integrity {
                    integrity.apply(&mut data, code);
                }
            }
            self.client_packet_write_count = self.client_packet_write_count.wrapping_add(1);
        }

        Ok(Some(data))
    }
}

#[cfg(test)]
mod definition_cache_tests {
    use super::*;
    use crate::protocol::PacketDefinition;

    #[test]
    fn explicit_cache_preserves_latest_lookup_and_session_override_precedence() {
        let mut catalog = ProtocolCatalog::default();
        for version in [1, 3] {
            catalog.messages.entry("TEST".into()).or_default().insert(
                version,
                PacketDefinition {
                    name: "TEST".into(),
                    version,
                    platform: None,
                    def_type: "def".into(),
                    is_custom: false,
                    readable: true,
                    writeable: true,
                    fields: vec![],
                    raw_source: "uint32 old_value\n".into(),
                },
            );
        }
        let mut d = Dispatch::new(Arc::new(catalog), Arc::new(PaddingTable::default()), 1, 100, 0, "pc", false);
        let (_, first) = d.get_compiled_definition("TEST", Some(1)).unwrap();
        let (_, hit) = d.get_compiled_definition("TEST", Some(1)).unwrap();
        assert!(Arc::ptr_eq(&first, &hit));
        assert_eq!(d.get_compiled_definition("TEST", None).unwrap().0, 3);
        assert!(d.get_compiled_definition("TEST", Some(2)).is_err());
        d.add_definition("TEST", 1, "byte changed\n", true).unwrap();
        let (_, changed) = d.get_compiled_definition("TEST", Some(1)).unwrap();
        assert!(!Arc::ptr_eq(&first, &changed));
        assert_eq!(d.get_compiled_definition("TEST", None).unwrap().0, 3);
        d.add_definition("TEST", 3, "byte latest\n", true).unwrap();
        let (_, latest) = d.get_compiled_definition("TEST", None).unwrap();
        assert!(latest.parse(&[5, 0, 1, 0, 7]).unwrap().contains_key("latest"));
        d.add_definition("TEST", 4, "byte newer\n", false).unwrap();
        assert_eq!(d.get_compiled_definition("TEST", None).unwrap().0, 4);
        d.add_definition("DYNAMIC", 9, "byte only\n", false).unwrap();
        assert_eq!(d.get_compiled_definition("DYNAMIC", None).unwrap().0, 9);
        assert!(d.get_compiled_definition("UNKNOWN", None).is_err());
    }

    fn with_hooks_ready(names: &[&str]) -> Dispatch {
        let mut catalog = ProtocolCatalog::default();
        for name in names {
            for version in [1, 2] {
                catalog.messages.entry((*name).into()).or_default().insert(
                    version,
                    PacketDefinition {
                        name: (*name).into(),
                        version,
                        platform: None,
                        def_type: "def".into(),
                        is_custom: false,
                        readable: true,
                        writeable: true,
                        fields: vec![],
                        raw_source: "byte first\nbyte second\n".into(),
                    },
                );
            }
        }
        let mut d = Dispatch::new(Arc::new(catalog), Arc::new(PaddingTable::default()), 1, 100, 0, "pc", false);
        for (at, name) in names.iter().enumerate() {
            d.add_opcode(*name, at as u16 + 1);
        }
        d
    }
    type Seen = Arc<std::sync::Mutex<Vec<(bool, Vec<String>)>>>;
    /// Notes whether each packet could be read the quick way, and its field names.
    fn watch(d: &mut Dispatch, name: &str, version: Option<u32>) -> Seen {
        let seen = Seen::default();
        let notes = seen.clone();
        d.hook_lazy_readonly("test", name, version, HookOptions::default(), move |d, view, _, _| {
            let quick = view.flat().is_some();
            assert_eq!(quick, view.compiled(d).is_some());
            let names = view.parsed(d).unwrap().keys().map(|name| name.to_string()).collect();
            notes.lock().unwrap().push((quick, names));
            None
        })
        .unwrap();
        seen
    }
    fn send(d: &mut Dispatch, code: u8) -> Vec<u8> {
        let sent = d.handle(vec![6, 0, code, 0, 7, 8], true, false).unwrap().unwrap();
        assert!(d.hook_errors.is_empty(), "{:?}", d.hook_errors);
        sent
    }
    fn last(seen: &Seen) -> (bool, String) {
        let (quick, names) = seen.lock().unwrap().last().unwrap().clone();
        (quick, names.join(" "))
    }

    #[test]
    fn a_new_definition_slows_down_only_the_hooks_that_need_it() {
        let mut d = with_hooks_ready(&["CHANGED", "OTHER"]);
        let latest = watch(&mut d, "CHANGED", None);
        let older = watch(&mut d, "CHANGED", Some(1));
        let other = watch(&mut d, "OTHER", None);
        let check = |d: &mut Dispatch, expected: [(bool, &str); 3]| {
            send(d, 1);
            send(d, 2);
            for (seen, (quick, names)) in [&latest, &older, &other].into_iter().zip(expected) {
                assert_eq!(last(seen), (quick, names.to_owned()));
            }
        };
        let same = (true, "first second");
        check(&mut d, [same; 3]);
        // A newer version isn't what the earlier hooks asked for or got.
        d.add_definition("CHANGED", 3, "byte newest\n", false).unwrap();
        check(&mut d, [same; 3]);
        assert!(!d.add_definition("CHANGED", 2, "byte refused\n", false).unwrap());
        d.add_definition("CHANGED", 2, "byte replaced\n", true).unwrap();
        check(&mut d, [(false, "replaced"), same, same]);
        d.add_definition("CHANGED", 1, "byte old\n", true).unwrap();
        d.add_definition("UNKNOWN", 1, "byte any\n", true).unwrap();
        check(&mut d, [(false, "replaced"), (false, "old"), same]);
        // Hooks added now start with the new one, and stay quick as well.
        let fresh = watch(&mut d, "CHANGED", Some(2));
        d.add_definition("UNKNOWN", 2, "byte any\n", true).unwrap();
        send(&mut d, 1);
        assert_eq!(last(&fresh), (true, "replaced".into()));
    }

    #[test]
    fn every_kind_of_hook_reads_and_writes_a_replaced_definition() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let mut d = with_hooks_ready(&["CHANGED"]);
        let calls = Arc::new(AtomicUsize::new(0));
        let change = |event: &BTreeMap<Name, FieldValue>, calls: &AtomicUsize| {
            calls.fetch_add(1, Ordering::Relaxed);
            let mut event = event.clone();
            let Some(FieldValue::Byte(value)) = event.get_mut("replaced") else { panic!("old definition") };
            *value += 1;
            event
        };
        let options = |order| HookOptions { order, ..HookOptions::default() };
        let count = calls.clone();
        d.hook_parsed("test", "CHANGED", None, options(1.0), move |_, event, _, _| {
            *event = change(event, &count);
            ParsedHookOutcome::Modified
        }).unwrap();
        let count = calls.clone();
        d.hook_parsed_cow("test", "CHANGED", None, options(2.0), move |_, event, _, _| CowHookOutcome::Modified(change(event, &count))).unwrap();
        let count = calls.clone();
        d.hook_lazy_cow("test", "CHANGED", None, options(3.0), move |d, view, _, _| CowHookOutcome::Modified(change(view.parsed(d).unwrap(), &count))).unwrap();
        let count = calls.clone();
        d.hook_parsed_readonly("test", "CHANGED", None, options(4.0), move |_, event, _, _| {
            change(event, &count);
            None
        }).unwrap();
        d.add_definition("CHANGED", 2, "byte replaced\n", true).unwrap();
        assert_eq!(send(&mut d, 1), [5, 0, 1, 0, 10]);
        assert_eq!(calls.load(Ordering::Relaxed), 4);
    }

    #[test]
    fn a_definition_replaced_during_its_packet_counts_for_the_hooks_after_it() {
        let mut d = with_hooks_ready(&["CHANGED", "OTHER"]);
        for name in ["CHANGED", "OTHER"] {
            let first = HookOptions { order: -1.0, ..HookOptions::default() };
            d.hook_raw("test", name, first, |d, _, _, _, _, _| {
                d.add_definition("CHANGED", 2, "byte replaced\n", true).unwrap();
                RawHookOutcome::Pass
            })
            .unwrap();
        }
        // In the same group as the hook after it, which is already being gone through.
        d.hook_event("test", "OTHER", HookOptions::default(), |d, _| {
            d.add_definition("CHANGED", 2, "byte again\n", true).unwrap();
            None
        })
        .unwrap();
        let (changed, other) = (watch(&mut d, "CHANGED", None), watch(&mut d, "OTHER", None));
        send(&mut d, 1);
        assert_eq!(last(&changed), (false, "replaced".into()));
        send(&mut d, 2);
        assert_eq!(last(&other).1, "first second");
    }

    #[test]
    fn a_hook_follows_its_opcode_to_another_name() {
        let mut d = with_hooks_ready(&["BEFORE", "AFTER"]);
        d.add_definition("AFTER", 2, "byte after\n", true).unwrap();
        let seen = watch(&mut d, "BEFORE", None);
        d.add_opcode("AFTER", 1);
        send(&mut d, 1);
        assert_eq!(last(&seen), (false, "after".into()));
        d.add_definition("UNKNOWN", 1, "byte any\n", true).unwrap();
        send(&mut d, 1);
        assert_eq!(last(&seen), (false, "after".into()));
    }
}
