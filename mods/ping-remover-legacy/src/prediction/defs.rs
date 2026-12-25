//! Local compiled-definition cache built from `Dispatch::definition_source`.
//! Preserves zero-allocation flat packet writing and lazy wire decoding across the plugin boundary.
use anyhow::Result;
use std::{
    collections::HashMap,
    sync::{Arc, LazyLock, Mutex},
};
use toolbox_core::CompiledDefinition;
use toolbox_plugin::Dispatch;

#[derive(Default)]
pub struct DefCache {
    entries: Mutex<HashMap<(String, u32), Arc<CompiledDefinition>>>,
}

impl DefCache {
    pub fn get(
        &self,
        dispatch: &mut Dispatch,
        name: &str,
        version: u32,
    ) -> Result<Arc<CompiledDefinition>> {
        let key = (name.to_owned(), version);
        if let Some(def) = self.entries.lock().unwrap().get(&key).cloned() {
            return Ok(def);
        }
        let def = compile(dispatch, name, version)?;
        self.entries.lock().unwrap().insert(key, def.clone());
        Ok(def)
    }
}

pub fn compile(
    dispatch: &mut Dispatch,
    name: &str,
    version: u32,
) -> Result<Arc<CompiledDefinition>> {
    let source = dispatch.definition_source(name, version)?;
    let has_padding = dispatch.has_packet_padding(name);
    Ok(Arc::new(toolbox_core::compile_def_str(&source, has_padding)?))
}

type StaticKey = (u32, u32, u32, bool, &'static str, u32);
static STANDARD_DEFS: LazyLock<Mutex<HashMap<StaticKey, Arc<CompiledDefinition>>>> =
    LazyLock::new(Default::default);

/// Cached compiled definition for standard TERA protocol messages (`S_ACTION_STAGE`,
/// `S_ACTION_END`, `S_INSTANT_MOVE`) keyed by protocol/patch/padding/version.
pub fn standard(
    dispatch: &mut Dispatch,
    name: &'static str,
    version: u32,
) -> Result<Arc<CompiledDefinition>> {
    let key = (
        dispatch.protocol_version(),
        dispatch.major_patch_version(),
        dispatch.minor_patch_version(),
        dispatch.has_packet_padding(name),
        name,
        version,
    );
    if let Some(def) = STANDARD_DEFS.lock().unwrap().get(&key).cloned() {
        return Ok(def);
    }
    let def = compile(dispatch, name, version)?;
    STANDARD_DEFS.lock().unwrap().insert(key, def.clone());
    Ok(def)
}
