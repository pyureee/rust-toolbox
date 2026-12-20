use anyhow::{anyhow, bail, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;

pub const CORE_MODULES: &[&str] = &["command", "tera-game-state"];

pub const README_FILE_NAMES: &[&str] = &[
    "readme.md",
    "readme.txt",
    "instructions.txt",
    "instructions.md",
];

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ModInfo {
    pub name: String,
    #[serde(rename = "rawName")]
    pub raw_name: String,
    pub path: String,
    pub keywords: Vec<String>,
    pub author: Value,
    pub description: Value,
    pub version: Value,
    #[serde(rename = "donationUrl")]
    pub donation_url: Value,
    pub options: Map<String, Value>,
    #[serde(rename = "drmKey")]
    pub drm_key: Value,
    #[serde(rename = "readmePath")]
    pub readme_path: Option<String>,
    #[serde(rename = "supportUrl")]
    pub support_url: Value,
    pub disabled: bool,
    #[serde(rename = "disableAutoUpdate", skip_serializing)]
    pub disable_auto_update: Option<bool>,
    pub dependencies: Vec<String>,
    pub conflicts: Vec<String>,
    pub packets: Map<String, Value>,
    #[serde(rename = "type")]
    pub mod_type: String,
    pub compatibility: String,
    #[serde(rename = "isCoreModule")]
    pub is_core_module: bool,
}

impl ModInfo {
    pub fn display_name(&self) -> String {
        if let Some(Value::String(gui_name)) = self.options.get("guiName") {
            if !gui_name.is_empty() {
                return gui_name.clone();
            }
        }
        if let Some(Value::String(cli_name)) = self.options.get("cliName") {
            if !cli_name.is_empty() {
                return cli_name.clone();
            }
        }
        self.raw_name.clone()
    }

    pub fn printable_name(&self) -> String {
        if let Some(Value::String(cli_name)) = self.options.get("cliName") {
            if !cli_name.is_empty() && cli_name != &self.name {
                return format!("\"{}\" ({})", cli_name, self.raw_name);
            }
        }
        format!("\"{}\"", self.raw_name)
    }

    pub fn has_settings_schema(&self) -> bool {
        let p = Path::new(&self.path);
        p.is_dir()
            && (p.join("settings_structure.js").exists()
                || self.options.contains_key("settingsVersion"))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InventorySummary {
    pub profile_path: String,
    pub mods_folder: String,
    pub total_entries: usize,
    pub enabled_entries: usize,
    pub disabled_entries: usize,
    pub legacy_entries: usize,
    pub compatible_entries: usize,
    pub disabled_names: Vec<String>,
    pub legacy_raw_names: Vec<String>,
    pub load_order: Vec<String>,
    pub mods: Vec<ModInfo>,
}

pub fn is_core_module_name(name: &str) -> bool {
    let lower = name.to_lowercase();
    CORE_MODULES.iter().any(|k| *k == lower)
}

fn is_js_truthy(val: Option<&Value>) -> bool {
    match val {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64().map(|f| f != 0.0 && !f.is_nan()).unwrap_or(false),
        Some(Value::String(s)) => !s.is_empty(),
        Some(Value::Array(_)) | Some(Value::Object(_)) => true,
    }
}

fn js_or(val: Option<&Value>, fallback: Value) -> Value {
    if is_js_truthy(val) {
        val.cloned().unwrap_or(fallback)
    } else {
        fallback
    }
}

fn ntfs_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    let mut it_a = a.encode_utf16();
    let mut it_b = b.encode_utf16();
    loop {
        match (it_a.next(), it_b.next()) {
            (Some(ca), Some(cb)) => {
                let la = char::from_u32(ca as u32)
                    .map(|c| c.to_uppercase().next().unwrap_or(c) as u32)
                    .unwrap_or(ca as u32);
                let lb = char::from_u32(cb as u32)
                    .map(|c| c.to_uppercase().next().unwrap_or(c) as u32)
                    .unwrap_or(cb as u32);
                if la != lb {
                    return la.cmp(&lb);
                }
            }
            (None, Some(_)) => return std::cmp::Ordering::Less,
            (Some(_), None) => return std::cmp::Ordering::Greater,
            (None, None) => return a.cmp(b),
        }
    }
}

pub fn list_modules(root_folder: &Path) -> Vec<String> {
    if !root_folder.exists() {
        return Vec::new();
    }
    let Ok(read_dir) = fs::read_dir(root_folder) else {
        return Vec::new();
    };
    let mut names = Vec::new();
    for entry in read_dir.flatten() {
        let file_name = entry.file_name();
        let Some(name) = file_name.to_str() else {
            continue;
        };
        if name.starts_with('.') || name.starts_with('_') {
            continue;
        }
        let entry_path = root_folder.join(name);
        let is_dir = fs::metadata(&entry_path)
            .map(|m| m.is_dir())
            .unwrap_or(false);
        if !name.ends_with(".js") && !is_dir {
            continue;
        }
        names.push(name.to_string());
    }
    names.sort_by(|a, b| ntfs_cmp(a, b));
    names
}

pub fn list_module_infos(root_folder: &Path) -> Vec<ModInfo> {
    list_modules(root_folder)
        .into_iter()
        .filter_map(|name| load_module_info(root_folder, &name).ok())
        .collect()
}

pub fn load_module_info(root_folder: &Path, name: &str) -> Result<ModInfo> {
    let module_path = root_folder.join(name);
    let meta = fs::metadata(&module_path)
        .with_context(|| format!("Failed to stat module path: {}", module_path.display()))?;

    let mut result = ModInfo {
        name: name.to_lowercase(),
        raw_name: name.to_string(),
        path: module_path.to_string_lossy().to_string(),
        keywords: Vec::new(),
        author: Value::Null,
        description: Value::Null,
        version: Value::Null,
        donation_url: Value::Null,
        options: Map::new(),
        drm_key: Value::Null,
        readme_path: None,
        support_url: Value::Null,
        disabled: false,
        disable_auto_update: None,
        dependencies: Vec::new(),
        conflicts: Vec::new(),
        packets: Map::new(),
        mod_type: String::new(),
        compatibility: String::new(),
        is_core_module: false,
    };

    let standalone = !meta.is_dir();
    if standalone {
        if !name.ends_with(".js") {
            bail!("Invalid mod {}", name);
        }
        result.mod_type = "standalone".to_string();
        result.compatibility = "legacy".to_string();
    } else {
        let module_json_path = module_path.join("module.json");
        let module_info_raw = fs::read_to_string(&module_json_path).ok();

        if module_info_raw.is_none() {
            result.mod_type = "regular".to_string();
            result.compatibility = "legacy".to_string();
        } else if let Some(raw_json) = module_info_raw {
            let module_info: Value = serde_json::from_str(&raw_json)
                .with_context(|| format!("Invalid module.json in {}", module_path.display()))?;
            let obj = module_info
                .as_object()
                .ok_or_else(|| anyhow!("module.json is not an object"))?;

            result.mod_type = "regular".to_string();
            result.compatibility = "compatible".to_string();

            if let Some(Value::Array(kw)) = obj.get("keywords") {
                result.keywords = kw
                    .iter()
                    .filter_map(|v| v.as_str().map(|s| s.to_string()))
                    .collect();
            }

            if let Some(Value::String(mod_name)) = obj.get("name") {
                if !mod_name.is_empty() {
                    result.name = mod_name.to_lowercase();
                    result.raw_name = mod_name.clone();
                }
            }

            result.author = js_or(obj.get("author"), Value::Null);
            result.description = js_or(obj.get("description"), Value::Null);
            result.version = js_or(obj.get("version"), Value::Null);
            result.donation_url = js_or(obj.get("donationUrl"), Value::Null);
            if let Some(Value::Object(opts)) = obj.get("options") {
                result.options = opts.clone();
            }
            result.drm_key = js_or(obj.get("drmKey"), Value::Null);
            result.support_url = js_or(obj.get("supportUrl"), Value::Null);

            if let Some(deps_val) = obj.get("dependencies") {
                if is_js_truthy(Some(deps_val)) {
                    if let Some(deps_obj) = deps_val.as_object() {
                        result.dependencies = deps_obj.keys().cloned().collect();
                    }
                }
            }

            if let Some(Value::Array(conflicts)) = obj.get("conflicts") {
                result.conflicts = conflicts
                    .iter()
                    .filter_map(|v| v.as_str().map(|s| s.to_string()))
                    .collect();
            }

            result.disable_auto_update = Some(is_js_truthy(obj.get("disableAutoUpdate")));
            result.disabled = is_js_truthy(obj.get("disabled"));

            // Legacy compatibility: options.niceName -> options.cliName
            if is_js_truthy(result.options.get("niceName")) {
                if let Some(nice_name) = result.options.remove("niceName") {
                    result.options.insert("cliName".to_string(), nice_name);
                }
            }

            if is_js_truthy(obj.get("category")) {
                let category = obj
                    .get("category")
                    .and_then(|v| v.as_str())
                    .unwrap_or_default();
                if category != "network" && category != "client" {
                    bail!("Invalid mod category {} ({})", category, result.raw_name);
                }
                if !result.keywords.iter().any(|k| k == category) {
                    result.keywords.push(category.to_string());
                }
            } else if !result.keywords.iter().any(|k| k == "network") {
                result.keywords.push("network".to_string());
            }

            // Try to load required defs from manifest.json
            if result.keywords.iter().any(|k| k == "network") {
                let manifest_path = module_path.join("manifest.json");
                if let Ok(manifest_str) = fs::read_to_string(&manifest_path) {
                    if let Ok(Value::Object(manifest_obj)) = serde_json::from_str(&manifest_str) {
                        if let Some(Value::Object(defs)) = manifest_obj.get("defs") {
                            result.packets = defs.clone();
                        }
                    }
                }
            }

            // Try to load module.config.json
            let config_path = module_path.join("module.config.json");
            if let Ok(config_str) = fs::read_to_string(&config_path) {
                if let Ok(Value::Object(config_obj)) = serde_json::from_str(&config_str) {
                    if let Some(disabled_val) = config_obj.get("disabled") {
                        result.disabled = is_js_truthy(Some(disabled_val));
                    }
                    if let Some(disable_upd_val) = config_obj.get("disableAutoUpdate") {
                        result.disable_auto_update = Some(is_js_truthy(Some(disable_upd_val)));
                    }
                    if let Some(drm_val) = config_obj.get("drmKey") {
                        if !drm_val.is_null() {
                            result.drm_key = drm_val.clone();
                        }
                    }
                }
            }

            // Try to detect readme file path
            if let Ok(entries) = fs::read_dir(&module_path) {
                let mut file_names: Vec<String> = entries
                    .flatten()
                    .filter_map(|e| e.file_name().into_string().ok())
                    .collect();
                file_names.sort_by(|a, b| ntfs_cmp(a, b));
                for file in file_names {
                    let lower = file.to_lowercase();
                    if README_FILE_NAMES.contains(&lower.as_str()) {
                        result.readme_path =
                            Some(module_path.join(&file).to_string_lossy().to_string());
                        break;
                    }
                }
            }
        }
    }

    result.is_core_module = is_core_module_name(&result.name);
    Ok(result)
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct LoadOrderResolution {
    pub load_order: Vec<String>,
    pub unload_order: Vec<String>,
    pub duplicate_errors: Vec<String>,
    pub missing_dependency_errors: Vec<(String, String)>,
    pub conflict_errors: Vec<(String, String)>,
}

pub fn resolve_load_order(mods: &[ModInfo]) -> LoadOrderResolution {
    let mut res = LoadOrderResolution::default();
    let mut installed_order: Vec<String> = Vec::new();
    let mut installed_map: HashMap<String, ModInfo> = HashMap::new();

    for info in mods {
        if !info.disabled {
            if installed_map.contains_key(&info.name) {
                res.duplicate_errors.push(info.raw_name.clone());
            } else {
                installed_order.push(info.name.clone());
                installed_map.insert(info.name.clone(), info.clone());
            }
        }
    }

    loop {
        let mut mod_removed = false;

        let snapshot_names = installed_order.clone();
        for name in &snapshot_names {
            let Some(info) = installed_map.get(name).cloned() else {
                continue;
            };
            for dep in &info.dependencies {
                let dep_lower = dep.to_lowercase();
                if !installed_map.contains_key(&dep_lower) {
                    res.missing_dependency_errors
                        .push((info.name.clone(), dep.clone()));
                    if installed_map.remove(name).is_some() {
                        installed_order.retain(|n| n != name);
                        mod_removed = true;
                    }
                }
            }
        }

        let snapshot_names = installed_order.clone();
        for name in &snapshot_names {
            let Some(info) = installed_map.get(name).cloned() else {
                continue;
            };
            for conflict in &info.conflicts {
                let conflict_lower = conflict.to_lowercase();
                if installed_map.contains_key(&conflict_lower) {
                    res.conflict_errors
                        .push((info.name.clone(), conflict.clone()));
                    if installed_map.remove(name).is_some() {
                        installed_order.retain(|n| n != name);
                        mod_removed = true;
                    }
                }
            }
        }

        if !mod_removed {
            break;
        }
    }

    let mut loaded: HashSet<String> = HashSet::new();
    // Core mods first
    for name in &installed_order {
        if is_core_module_name(name) && !loaded.contains(name) {
            loaded.insert(name.clone());
            res.load_order.push(name.clone());
        }
    }
    // Non-core mods next
    for name in &installed_order {
        if !is_core_module_name(name) && !loaded.contains(name) {
            loaded.insert(name.clone());
            res.load_order.push(name.clone());
        }
    }

    // Unload order: non-core mods first, then core mods (matching `ModManager.unloadAll` in `bin/mod-manager.js`)
    for name in &res.load_order {
        if !is_core_module_name(name) {
            res.unload_order.push(name.clone());
        }
    }
    for name in &res.load_order {
        if is_core_module_name(name) {
            res.unload_order.push(name.clone());
        }
    }

    res
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModSettingsEnvelope {
    pub version: Value,
    pub data: Value,
}

impl ModSettingsEnvelope {
    pub fn encode_bigint_i64(val: i64) -> Value {
        Value::String(format!("BIGINT:{}", val))
    }

    pub fn decode_bigint_i64(val: &Value) -> Option<i64> {
        val.as_str()
            .and_then(|s| s.strip_prefix("BIGINT:"))
            .and_then(|num| num.parse::<i64>().ok())
            .or_else(|| val.as_i64())
    }
}

impl ModInfo {
    pub fn settings_version(&self) -> Option<Value> {
        self.options.get("settingsVersion").cloned()
    }

    pub fn settings_file_path(&self) -> Option<std::path::PathBuf> {
        self.settings_version()?;
        let fname = self
            .options
            .get("settingsFile")
            .and_then(|v| v.as_str())
            .unwrap_or("module_settings.json");
        Some(Path::new(&self.path).join(fname))
    }

    pub fn settings_migrator_path(&self) -> Option<std::path::PathBuf> {
        self.settings_version()?;
        let fname = self
            .options
            .get("settingsMigrator")
            .and_then(|v| v.as_str())
            .unwrap_or("module_settings_migrator.js");
        Some(Path::new(&self.path).join(fname))
    }

    pub fn settings_autosave_on_close(&self) -> bool {
        self.options
            .get("settingsAutosaveOnClose")
            .and_then(|v| v.as_bool())
            .unwrap_or(true)
    }
}

pub fn load_mod_settings_envelope(mod_info: &ModInfo) -> Result<Option<ModSettingsEnvelope>> {
    let Some(settings_path) = mod_info.settings_file_path() else {
        return Ok(None);
    };
    if !settings_path.exists() {
        return Ok(None);
    }
    let raw = fs::read_to_string(&settings_path)
        .with_context(|| format!("Failed to read {}", settings_path.display()))?;
    let parsed: Value = serde_json::from_str(&raw)
        .with_context(|| format!("Invalid JSON in {}", settings_path.display()))?;
    if let Some(obj) = parsed.as_object() {
        if let (Some(ver), Some(data)) = (obj.get("version"), obj.get("data")) {
            return Ok(Some(ModSettingsEnvelope {
                version: ver.clone(),
                data: data.clone(),
            }));
        }
    }
    Ok(Some(ModSettingsEnvelope {
        version: mod_info.settings_version().unwrap_or(Value::Null),
        data: parsed,
    }))
}

pub fn save_mod_settings_envelope_atomic(
    mod_info: &ModInfo,
    envelope: &ModSettingsEnvelope,
) -> Result<()> {
    let Some(settings_path) = mod_info.settings_file_path() else {
        return Ok(());
    };
    let mut buf = Vec::new();
    let formatter = serde_json::ser::PrettyFormatter::with_indent(b"    ");
    let mut ser = serde_json::Serializer::with_formatter(&mut buf, formatter);
    envelope.serialize(&mut ser)?;
    crate::profile::atomic_write(&settings_path, &buf)?;
    Ok(())
}

fn load_module_config_file(mod_info: &ModInfo) -> Result<Map<String, Value>> {
    if mod_info.compatibility != "compatible" {
        bail!(
            "Trying to change configuration for incompatible module {}!",
            mod_info.name
        );
    }
    let config_path = Path::new(&mod_info.path).join("module.config.json");
    if let Ok(raw) = fs::read_to_string(&config_path) {
        if let Ok(Value::Object(map)) = serde_json::from_str(&raw) {
            return Ok(map);
        }
    }
    let mut map = Map::new();
    map.insert("disabled".to_string(), Value::Bool(mod_info.disabled));
    Ok(map)
}

fn store_module_config_file(mod_info: &ModInfo, data: &Map<String, Value>) -> Result<()> {
    if mod_info.compatibility != "compatible" {
        bail!(
            "Trying to change configuration for incompatible module {}!",
            mod_info.name
        );
    }
    let mod_dir = Path::new(&mod_info.path);
    let config_path = mod_dir.join("module.config.json");
    let mut buf = Vec::new();
    let formatter = serde_json::ser::PrettyFormatter::with_indent(b"    ");
    let mut ser = serde_json::Serializer::with_formatter(&mut buf, formatter);
    Value::Object(data.clone()).serialize(&mut ser)?;
    crate::profile::atomic_write(&config_path, &buf)?;
    Ok(())
}

pub fn set_load_enabled(mod_info: &mut ModInfo, enabled: bool) -> Result<()> {
    let mut cfg = load_module_config_file(mod_info)?;
    cfg.insert("disabled".to_string(), Value::Bool(!enabled));
    store_module_config_file(mod_info, &cfg)?;
    mod_info.disabled = !enabled;
    Ok(())
}

pub fn toggle_load(mod_info: &mut ModInfo) -> Result<()> {
    set_load_enabled(mod_info, mod_info.disabled)
}

pub fn compute_mod_source_hash(mod_path: &Path) -> Result<String> {
    if !mod_path.exists() {
        bail!("Mod path does not exist: {}", mod_path.display());
    }
    if mod_path.is_file() {
        let bytes = fs::read(mod_path)?;
        let file_hash = format!("{:x}", Sha256::digest(&bytes));
        let file_name = mod_path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or_default();
        let entry = format!("{}:{}", file_name, file_hash);
        return Ok(format!("{:x}", Sha256::digest(entry.as_bytes())));
    }

    let mut records = Vec::new();
    fn walk(dir: &Path, base: &Path, out: &mut Vec<String>) -> Result<()> {
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            let full = entry.path();
            let ft = entry.file_type()?;
            if ft.is_dir() {
                walk(&full, base, out)?;
            } else if ft.is_file() {
                let rel = full
                    .strip_prefix(base)
                    .unwrap_or(&full)
                    .to_string_lossy()
                    .replace('\\', "/");
                let bytes = fs::read(&full)?;
                let hash = format!("{:x}", Sha256::digest(&bytes));
                out.push(format!("{}:{}", rel, hash));
            }
        }
        Ok(())
    }
    walk(mod_path, mod_path, &mut records)?;
    records.sort();
    let joined = records.join("\n");
    Ok(format!("{:x}", Sha256::digest(joined.as_bytes())))
}

pub fn build_inventory(profile_path: &Path) -> Result<InventorySummary> {
    let mods_folder = if profile_path.join("mods").is_dir() {
        profile_path.join("mods")
    } else {
        profile_path.to_path_buf()
    };
    let mods = list_module_infos(&mods_folder);
    let total_entries = mods.len();
    let enabled_entries = mods.iter().filter(|m| !m.disabled).count();
    let disabled_entries = mods.iter().filter(|m| m.disabled).count();
    let legacy_entries = mods.iter().filter(|m| m.compatibility == "legacy").count();
    let compatible_entries = mods
        .iter()
        .filter(|m| m.compatibility == "compatible")
        .count();
    let disabled_names = mods
        .iter()
        .filter(|m| m.disabled)
        .map(|m| m.name.clone())
        .collect();
    let legacy_raw_names = mods
        .iter()
        .filter(|m| m.compatibility == "legacy")
        .map(|m| m.raw_name.clone())
        .collect();
    let resolution = resolve_load_order(&mods);

    Ok(InventorySummary {
        profile_path: profile_path.to_string_lossy().to_string(),
        mods_folder: mods_folder.to_string_lossy().to_string(),
        total_entries,
        enabled_entries,
        disabled_entries,
        legacy_entries,
        compatible_entries,
        disabled_names,
        legacy_raw_names,
        load_order: resolution.load_order,
        mods,
    })
}
