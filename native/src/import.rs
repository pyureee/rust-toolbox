//! Read-only legacy inventory and transactional native-profile import.
use crate::profile::{Module, Profile};
use anyhow::{ensure, Context, Result};
use base64::Engine as _;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

const CAMERA_SOURCES: &[(&str, &str)] = &[
    (
        "index.js",
        "43b700d790eb74f495297d96150153d6f9f6c9dc222f30c2ee0a94745e2beccb",
    ),
    (
        "settings_migrator.js",
        "a43d4169bf88085644783fecddcd9efe5ac7a6c5344eb7f1230ae6f2c4d2ffb9",
    ),
    (
        "settings_structure.js",
        "fff452ea625feece26b0630537ed21f43a39e8c542f5bd1017d60ba4ca00f59e",
    ),
];
const EQUIP_SOURCE: &str = "731d8bd8ab34ada4dc8c5dee5ab235a1e9f065714c7a5941a06073958016f85a";

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileRecord {
    pub path: String,
    pub sha256: String,
    pub bytes: u64,
    pub category: String,
    pub disposition: String,
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModuleRecord {
    pub id: String,
    pub source_path: String,
    pub enabled: bool,
    pub files: Vec<FileRecord>,
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportReport {
    pub format_version: u32,
    pub source: String,
    pub modules: Vec<ModuleRecord>,
    pub excluded: Vec<String>,
    pub protocol_builtins: Vec<String>,
    pub source_changed: bool,
}

fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
fn normalized_digest(bytes: &[u8]) -> Result<String> {
    Ok(digest(
        String::from_utf8(bytes.to_vec())?
            .replace("\r\n", "\n")
            .as_bytes(),
    ))
}

fn regular(path: &Path) -> Result<()> {
    let meta = fs::symlink_metadata(path)?;
    ensure!(
        !meta.file_type().is_symlink(),
        "Import refuses symbolic links: {}",
        path.display()
    );
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        ensure!(
            meta.file_attributes() & 0x400 == 0,
            "Import refuses reparse points: {}",
            path.display()
        );
    }
    Ok(())
}

fn files(root: &Path) -> Result<Vec<PathBuf>> {
    regular(root)?;
    if root.is_file() {
        return Ok(vec![root.to_owned()]);
    }
    let mut result = vec![];
    for entry in fs::read_dir(root)? {
        let path = entry?.path();
        regular(&path)?;
        if path.is_dir() {
            result.extend(files(&path)?);
        } else if path.is_file() {
            result.push(path);
        }
    }
    result.sort();
    Ok(result)
}

fn write(path: &Path, bytes: &[u8]) -> Result<()> {
    fs::create_dir_all(path.parent().context("Missing destination parent")?)?;
    fs::write(path, bytes)?;
    Ok(())
}

fn settings_file(info: &toolbox_core::ModInfo, path: &str) -> bool {
    if info.name == "packet-logger" && path == "savedData.json" {
        return true;
    }
    info.options.get("settingsFile").and_then(Value::as_str) == Some(path)
        || matches!(path, "config.json" | "settings.json")
        || path.starts_with("config/")
        || path.starts_with("settings/")
}

fn asset(path: &str) -> bool {
    // Unrecognized content is recorded for a port, never silently installed.
    let filename = Path::new(path)
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("")
        .to_ascii_uppercase();
    if matches!(
        filename.as_str(),
        "LICENSE" | "LICENCE" | "COPYING" | "NOTICE" | "AUTHORS"
    ) || filename.starts_with("LICENSE-")
        || filename.starts_with("LICENCE-")
    {
        return true;
    }
    matches!(
        Path::new(path)
            .extension()
            .and_then(|ext| ext.to_str())
            .unwrap_or("")
            .to_ascii_lowercase()
            .as_str(),
        "json"
            | "xml"
            | "txt"
            | "md"
            | "csv"
            | "ini"
            | "cfg"
            | "png"
            | "jpg"
            | "jpeg"
            | "gif"
            | "ico"
            | "svg"
            | "wav"
            | "mp3"
            | "ogg"
            | "gpk"
            | "def"
            | "map"
            | "fbs"
    )
}

fn data_target(scripts: Option<&serde_json::Map<String, Value>>, relative: &str) -> Option<String> {
    let scripts = scripts?;
    if let Some(target) = scripts.get(relative).and_then(Value::as_str) {
        return Some(target.into());
    }
    for (pattern, target) in scripts {
        let Some((prefix, suffix)) = pattern.split_once('*') else {
            continue;
        };
        let Some(target) = target.as_str() else {
            continue;
        };
        let Some(middle) = relative
            .strip_prefix(prefix)
            .and_then(|path| path.strip_suffix(suffix))
        else {
            continue;
        };
        if middle.is_empty() || middle.contains(['/', '\\']) {
            continue;
        }
        if target.matches('*').count() != 1 {
            continue;
        }
        return Some(target.replacen('*', middle, 1));
    }
    None
}

/// The name and author shown in My Mods.
fn details(info: &toolbox_core::ModInfo) -> crate::desktop::ModDetails {
    let mut details = crate::desktop::details(info);
    if info.name == crate::achievements::ID {
        // The original only has its folder name and no settings.
        details.name = crate::achievements::NAME.into();
        details.settings = true;
    }
    details
}

/// The old TCC is a program of its own that the Toolbox only started. Its settings and what it remembers
/// about the characters come along; the Rust TCC does the rest.
fn tcc(staging: &Path, info: &toolbox_core::ModInfo, source: &Path) -> Result<(Module, ModuleRecord)> {
    let shipped: crate::profile::Profile = serde_json::from_str(include_str!("../../release/defaults/profile.json"))?;
    let mut module = shipped.modules.into_iter().find(|module| module.id == crate::tcc::ID).context("TCC is missing from the release profile")?;
    module.enabled = !info.disabled;
    let target = staging.join("modules").join(crate::tcc::ID);
    let mut files_seen = vec![];
    for path in files(source)? {
        let relative = path.strip_prefix(source)?.to_string_lossy().replace('\\', "/");
        let own = relative == toolbox_tcc::settings::FILE || relative.starts_with("resources/config/") || relative == "resources/data/dungeon-defs.tsv"
            || relative == "resources/data/monsters/monsters-override.xml";
        if !own {
            continue;
        }
        let bytes = fs::read(&path)?;
        write(&target.join(&relative), &bytes)?;
        files_seen.push(FileRecord { path: relative, sha256: digest(&bytes), bytes: bytes.len() as u64, category: "settings".into(), disposition: "copied-data".into() });
    }
    write(&target.join("config.json"), &serde_json::to_vec_pretty(&json!({"enabled": module.enabled}))?)?;
    let record = ModuleRecord { id: module.id.clone(), source_path: source.to_string_lossy().into_owned(), enabled: module.enabled, files: files_seen };
    Ok((module, record))
}

fn module(
    root: &Path,
    staging: &Path,
    info: &toolbox_core::ModInfo,
) -> Result<(Module, ModuleRecord)> {
    ensure!(
        info.name != "skill-emulator",
        "Excluded module reached importer"
    );
    ensure!(
        Path::new(&info.name).components().count() == 1 && !info.name.starts_with('.'),
        "Invalid canonical module ID"
    );
    let source = Path::new(&info.path);
    ensure!(
        source
            .canonicalize()?
            .starts_with(root.join("mods").canonicalize()?),
        "Module path escaped source inventory"
    );
    if info.name.eq_ignore_ascii_case(crate::tcc::ID) {
        return tcc(staging, info, source);
    }
    let mut records = vec![];
    let mut executable = BTreeMap::new();
    let mut code_hashes = vec![];
    let mut settings_hashes = vec![];
    let revisions = crate::ports::revisions_shared();
    let data_scripts = revisions
        .get(&info.name)
        .and_then(|revision| revision.get("dataScripts"))
        .and_then(Value::as_object);
    let mut data_script_error = None;
    for path in files(source)? {
        let relative = if source.is_file() {
            path.file_name()
                .context("Missing module name")?
                .to_string_lossy()
                .into_owned()
        } else {
            path.strip_prefix(source)?
                .to_string_lossy()
                .replace('\\', "/")
        };
        let bytes = fs::read(&path)?;
        let sha = digest(&bytes);
        let retired_tree = info.name == "packet-logger"
            && revisions[&info.name]["retiredRoots"]
                .as_array()
                .is_some_and(|roots| {
                    roots
                        .iter()
                        .filter_map(Value::as_str)
                        .any(|prefix| relative.starts_with(prefix))
                });
        let retired_web = retired_tree
            && revisions[&info.name]["retiredFiles"][&relative].as_str() == Some(sha.as_str());
        let retired_helper = info.name == "macro-maker"
            && crate::macro_maker::retired::recognized(&relative, &bytes, &revisions[&info.name]);
        // The original writes launch.log next to its code at every game launch, and data/selected.gpk
        // (through a temporary file) when the colors in config.json change; both are rebuilt.
        let runtime_log = info.name == crate::ninja_skill_effects::ID
            && (relative == "launch.log" || relative.starts_with("data/selected.gpk"));
        let is_metadata = relative.starts_with(".git/")
            || runtime_log
            || relative == ".git"
            || relative.starts_with(".github/")
            || relative.ends_with("/.gitignore")
            || matches!(
                relative.as_str(),
                "module.json"
                    | "module.config.json"
                    | "module.json.sig"
                    | "manifest.json"
                    | "package.json"
                    | "package-lock.json"
                    | ".gitignore"
                    | ".gitattributes"
                    | ".editorconfig"
                    | ".npmignore"
                    | "ahk/.gitkeep"
            );
        let data_target = data_target(data_scripts, &relative);
        let is_setting = settings_file(info, &relative) || data_target.is_some();
        let is_source = matches!(
            path.extension()
                .and_then(|ext| ext.to_str())
                .unwrap_or("")
                .to_ascii_lowercase()
                .as_str(),
            "js" | "cjs" | "mjs" | "ahk" | "node" | "exe" | "dll" | "bat" | "cmd" | "ps1" | "wasm"
        );
        if (is_source || retired_tree && !retired_web)
            && data_target.is_none()
            && !retired_helper
            && !retired_web
        {
            executable.insert(
                relative.clone(),
                normalized_digest(&bytes).unwrap_or_else(|_| sha.clone()),
            );
            code_hashes.push(format!("{relative}:{sha}"));
        }
        if retired_web {
            code_hashes.push(format!("{relative}:{sha}"));
        }
        if is_setting {
            settings_hashes.push(format!("{relative}:{sha}"));
        }
        let log_data = info.name == "packet-logger"
            && relative.starts_with("logs/")
            && relative.ends_with(".bin");
        // The recolorable effects that are not in the base package.
        let mod_data = info.name == crate::ninja_skill_effects::ID && relative == "data/extra.bin";
        let copy = !retired_tree && !is_metadata && !is_source && (asset(&relative) || log_data || mod_data);
        let mut converted = false;
        if let Some(target) = data_target.as_deref() {
            ensure!(
                Path::new(target)
                    .components()
                    .all(|part| matches!(part, std::path::Component::Normal(_))),
                "Converted settings path escaped its module"
            );
            match std::str::from_utf8(&bytes)
                .map_err(anyhow::Error::from)
                .and_then(|text| {
                    if info.name == "battle-notify" {
                        crate::const_data::literal(text)
                    } else {
                        crate::const_data::object(text)
                    }
                }) {
                Ok(data) => {
                    write(
                        &staging.join("modules").join(&info.name).join(target),
                        &serde_json::to_vec_pretty(&data)?,
                    )?;
                    converted = true;
                }
                Err(error) => {
                    data_script_error = Some(format!(
                        "Configuration {relative} requires a port: {error:#}"
                    ))
                }
            }
        }
        if copy {
            write(
                &staging.join("modules").join(&info.name).join(&relative),
                &bytes,
            )?;
        }
        records.push(FileRecord {
            path: relative,
            sha256: sha,
            bytes: bytes.len() as u64,
            category: if is_metadata {
                "metadata"
            } else if is_setting {
                "settings"
            } else if is_source {
                "executable"
            } else {
                "content"
            }
            .into(),
            disposition: if retired_web {
                "retired-web-runtime"
            } else if retired_tree {
                "requires-port"
            } else if retired_helper {
                "retired-generated-helper"
            } else if converted {
                "converted-data"
            } else if copy {
                "copied-data"
            } else if is_metadata {
                "recorded-metadata"
            } else {
                "requires-port"
            }
            .into(),
        });
    }
    let verified_camera = info.name == "camera-control"
        && info.options.get("settingsVersion") == Some(&json!(2))
        && info.options.get("settingsFile") == Some(&json!("config.json"))
        && info.options.get("settingsMigrator") == Some(&json!("settings_migrator.js"))
        && !source.join("package.json").exists()
        && records
            .iter()
            .filter(|file| file.disposition == "requires-port")
            .all(|file| CAMERA_SOURCES.iter().any(|(name, _)| *name == file.path))
        && executable.len() == CAMERA_SOURCES.len()
        && CAMERA_SOURCES
            .iter()
            .all(|(name, hash)| executable.get(*name).is_some_and(|actual| actual == hash));
    let verified = data_script_error.is_none()
        && (verified_camera
            || (crate::ports::revision_matches(info, &executable)
                && records
                    .iter()
                    .filter(|file| file.disposition == "requires-port")
                    .all(|file| executable.contains_key(&file.path))));
    if verified_camera {
        if let Some(setting) = info.options.get("settingsFile").and_then(Value::as_str) {
            ensure!(
                !Path::new(setting).as_os_str().is_empty()
                    && Path::new(setting)
                        .components()
                        .all(|part| matches!(part, std::path::Component::Normal(_))),
                "Settings filename must stay inside the module"
            );
            let path = source.join(setting);
            if path.is_file() {
                regular(&path)?;
                write(&staging.join("camera-control.json"), &fs::read(path)?)?;
            }
        }
    }
    if info.name == crate::achievements::ID {
        let file = staging.join("modules").join(&info.name).join("config.json");
        if !file.exists() {
            write(&file, &serde_json::to_vec_pretty(&crate::achievements::settings_file())?)?;
        }
    }
    code_hashes.sort();
    settings_hashes.sort();
    let mut dependencies = info.dependencies.clone();
    if matches!(info.name.as_str(), "ping-remover-legacy" | "lotus-cycle" | "true-everful-nostrum" | "party-deaths-notifier"
        | "warrior-scythe-counter" | "warrior-edge-ui" | "preset-switch")
        && !dependencies.iter().any(|id| id == "tera-game-state")
    {
        dependencies.push("tera-game-state".into());
    }
    let module=Module {id:info.name.clone(),enabled:!info.disabled,implementation:if verified{"native-fixture"}else{"needs-porting"}.into(),
        source_hash:digest(code_hashes.join("\n").as_bytes()),settings_hash:digest(settings_hashes.join("\n").as_bytes()),
        dependencies,conflicts:info.conflicts.clone(),
        command_prefix:info.options.get("cliName").and_then(Value::as_str).filter(|name|!name.is_empty()).unwrap_or(&info.raw_name).to_owned(),
        reloadable:info.options.get("reloadable").is_some_and(crate::settings::truthy),
        reason:if verified{"Exact executable source revision recognized; native fixture coverage, gameplay qualification pending"}
        else if info.name=="camera-control"{"Unrecognized or locally modified Camera Control executable revision; activation rejected"}
        else{"Implementation has not yet passed the native port contract"}.into()};
    Ok((
        module,
        ModuleRecord {
            id: info.name.clone(),
            source_path: source.to_string_lossy().into_owned(),
            enabled: !info.disabled,
            files: records,
        },
    ))
}

/// Convert a local mod into data for an already compiled native implementation.
/// The selected JavaScript is fingerprinted, never executed or retained.
pub fn install_local_native(
    root: &Path,
    source: &Path,
) -> Result<(String, crate::desktop::ModDetails)> {
    regular(source)?;
    let source = source.canonicalize()?;
    let name = source
        .file_name()
        .and_then(|name| name.to_str())
        .context("Invalid mod filename")?;
    let legacy = tempfile::tempdir()?;
    let mods = legacy.path().join("mods");
    fs::create_dir_all(&mods)?;
    if source.is_file() {
        fs::copy(&source, mods.join(name))?;
    } else {
        for file in files(&source)? {
            write(
                &mods.join(name).join(file.strip_prefix(&source)?),
                &fs::read(file)?,
            )?;
        }
    }
    let mut info = toolbox_core::load_module_info(&mods, name)?;
    if info.name == crate::ninja_skill_effects::SOURCE_ID {
        // june's cute-ninja (formerly Ninja Skill Colors, ninja-red-trial) is installed under its
        // native name.
        info.name = crate::ninja_skill_effects::ID.into();
        info.options.insert("guiName".into(), json!("Ninja Skill Effects"));
        info.options.insert("cliName".into(), json!(crate::ninja_skill_effects::ID));
    }
    ensure!(
        info.name != "skill-emulator",
        "Skill Emulator is excluded from this build"
    );
    let staging = tempfile::tempdir_in(root)?;
    let (mut entry, _) = module(legacy.path(), staging.path(), &info)?;
    ensure!(
        entry.is_ported(),
        "This executable revision has no compiled native Rust port"
    );
    let mut profile = Profile::load(root)?;
    ensure!(
        !profile.modules.iter().any(|module| module.id == entry.id),
        "This module is already installed; remove it first to preserve its backup"
    );
    let id = entry.id.clone();
    let on = std::mem::take(&mut entry.enabled);
    profile.modules.push(entry);
    if on {
        // This also turns on the mods it needs, which are off in a new installation.
        crate::desktop::toggle(&mut profile, &id)?;
    } else {
        profile.ensure_startable()?;
    }
    let target = root.join("modules").join(&id);
    ensure!(!target.exists(), "Module folder already exists");
    fs::create_dir_all(root.join("modules"))?;
    let assets = staging.path().join("modules").join(&id);
    if !assets.exists() {
        fs::create_dir_all(&assets)?;
    }
    fs::rename(&assets, &target)?;
    if id == crate::ninja_skill_effects::ID {
        // The session map anchor (see ninja_skill_effects::ANCHOR) is Instant Everything's card
        // window GPK, taken from the same mods folder as in the original Toolbox.
        let file = format!("{}.gpk", crate::ninja_skill_effects::ANCHOR);
        let anchor = source
            .parent()
            .map(|mods| mods.join("instant-everything/client").join(&file))
            .and_then(|path| fs::read(path).ok())
            .filter(|bytes| format!("{:x}", Sha256::digest(bytes)) == crate::ninja_skill_effects::ANCHOR_SHA256);
        if let Some(bytes) = anchor {
            write(&target.join("data").join(file), &bytes)?;
        }
    }
    if let Err(error) = crate::desktop::write_json(&root.join("profile.json"), &profile) {
        let _ = fs::rename(&target, &assets);
        return Err(error);
    }
    let detail = details(&info);
    let mut catalog = crate::desktop::catalog(root, &profile.modules)?;
    catalog.insert(id.clone(), detail.clone());
    crate::desktop::write_json(&root.join("module-catalog.json"), &catalog)?;
    Ok((id, detail))
}

fn protocol(source: &Path, staging: &Path) -> Result<Vec<String>> {
    let raw = fs::read(source.join("data/data.json"))?;
    let mut data: Value = serde_json::from_slice(&raw)?;
    let mut builtins = vec![];
    if let Some(definitions) = data.get_mut("protocol").and_then(Value::as_object_mut) {
        let scripts: Vec<_> = definitions
            .keys()
            .filter(|name| name.ends_with(".js"))
            .cloned()
            .collect();
        for name in scripts {
            let bytes = base64::engine::general_purpose::STANDARD.decode(
                definitions[&name]
                    .as_str()
                    .context("Invalid encoded protocol")?,
            )?;
            ensure!(
                name == "C_CHANGE_EQUIP_PRESET.1.js" && normalized_digest(&bytes)? == EQUIP_SOURCE,
                "Unsupported executable protocol definition: {name}"
            );
            definitions.remove(&name);
            let replacement = "C_CHANGE_EQUIP_PRESET.1.def";
            ensure!(
                !definitions.contains_key(replacement),
                "Conflicting built-in protocol definition"
            );
            definitions.insert(
                replacement.into(),
                json!(base64::engine::general_purpose::STANDARD
                    .encode("# Rust built-in C_CHANGE_EQUIP_PRESET.1\n")),
            );
            builtins.push(name);
        }
    }
    write(&staging.join("data/data.json"), &serde_json::to_vec(&data)?)?;
    for path in files(&source.join("data"))? {
        let relative = path.strip_prefix(source.join("data"))?;
        if relative == Path::new("data.json") {
            continue;
        }
        let extension = path.extension().and_then(|ext| ext.to_str()).unwrap_or("");
        ensure!(
            matches!(extension, "json" | "map" | "def" | "md"),
            "Unsupported protocol resource: {}",
            relative.display()
        );
        write(&staging.join("data").join(relative), &fs::read(path)?)?;
    }
    let padding =
        source.join("node_modules/tera-network-proxy/lib/connection/integrity/data/padding.json");
    ensure!(padding.is_file(), "Source padding table is missing");
    regular(&padding)?;
    write(&staging.join("data/padding.json"), &fs::read(padding)?)?;
    Ok(builtins)
}

/// Preserve flags and resources; unported enabled modules remain explicit start blockers.
pub fn import_profile(
    source: &Path,
    destination: &Path,
    protocol_version: u32,
    major: u32,
    minor: u32,
) -> Result<ImportReport> {
    regular(source)?;
    let source = source.canonicalize()?;
    ensure!(
        source.join("mods").is_dir() && source.join("data/data.json").is_file(),
        "Choose a legacy Toolbox profile"
    );
    let destination = std::path::absolute(destination)?;
    let parent = destination.parent().context("Missing import parent")?;
    ensure!(
        !parent.starts_with(&source),
        "Native destination must be outside the source installation"
    );
    let mut ancestor = parent;
    while !ancestor.exists() {
        ancestor = ancestor.parent().context("Missing import volume")?;
    }
    ensure!(
        !ancestor.canonicalize()?.starts_with(&source),
        "Native destination resolves inside the source installation"
    );
    fs::create_dir_all(parent)?;
    let parent = parent.canonicalize()?;
    ensure!(
        !parent.starts_with(&source),
        "Native destination must be outside the source installation"
    );
    let destination = parent.join(
        destination
            .file_name()
            .context("Missing destination name")?,
    );
    ensure!(
        !destination.try_exists()?,
        "Native import destination already exists"
    );
    let staging = tempfile::tempdir_in(&parent)?;
    let inventory = toolbox_core::build_inventory(&source)?;
    let mut modules = vec![];
    let mut records = vec![];
    let mut excluded = vec![];
    ensure!(
        toolbox_core::list_modules(&source.join("mods")).len() == inventory.mods.len(),
        "Source contains an invalid module manifest; repair it before importing"
    );
    let original_infos = inventory.mods.clone();
    let ui_catalog: std::collections::BTreeMap<_, _> = original_infos
        .iter()
        .filter(|info| !info.name.eq_ignore_ascii_case("skill-emulator"))
        .map(|info| (info.name.clone(), details(info)))
        .collect();
    write(
        &staging.path().join("module-catalog.json"),
        &serde_json::to_vec_pretty(&ui_catalog)?,
    )?;
    for info in inventory.mods {
        if info.name.eq_ignore_ascii_case("skill-emulator")
            || info.raw_name.eq_ignore_ascii_case("skill-emulator")
        {
            excluded.push(info.name);
            continue;
        }
        let (entry, record) = module(&source, staging.path(), &info)?;
        modules.push(entry);
        records.push(record);
    }
    let builtins = protocol(&source, staging.path())?;
    let profile = Profile {
        format_version: 2,
        interface_listen: "127.0.0.1:0".parse()?,
        protocol_version,
        major_patch_version: major,
        minor_patch_version: minor,
        platform: "pc".into(),
        camera_enabled: modules.iter().any(|module| {
            module.id == "camera-control"
                && module.enabled
                && module.implementation == "native-fixture"
        }),
        modules,
        camera_settings: PathBuf::from("camera-control.json"),
        check_integrity: true,
    };
    write(
        &staging.path().join("profile.json"),
        &serde_json::to_vec_pretty(&profile)?,
    )?;
    Profile::load(staging.path())?;
    let catalog = toolbox_core::ProtocolCatalog::load(&staging.path().join("data"), "pc", major)?;
    ensure!(
        !catalog
            .merged_opcode_map(&protocol_version.to_string())
            .is_empty(),
        "Selected protocol has no opcode map"
    );
    // A concurrent source settings/code edit is reported as an unsuccessful
    // import. Publishing a mixture of old and new revisions would break parity.
    for record in &records {
        let base = Path::new(&record.source_path);
        ensure!(
            files(base)?.len() == record.files.len(),
            "Source file inventory changed during import: {}",
            record.id
        );
        for file in &record.files {
            let path = if base.is_file() {
                base.to_owned()
            } else {
                base.join(&file.path)
            };
            ensure!(
                digest(&fs::read(path)?) == file.sha256,
                "Source changed during import: {}/{}",
                record.id,
                file.path
            );
        }
    }
    for original in original_infos.iter().filter(|info| {
        !info.name.eq_ignore_ascii_case("skill-emulator")
            && !info.raw_name.eq_ignore_ascii_case("skill-emulator")
    }) {
        let folder = Path::new(&original.path)
            .file_name()
            .and_then(|name| name.to_str())
            .context("Invalid source module folder")?;
        ensure!(
            toolbox_core::load_module_info(&source.join("mods"), folder)? == *original,
            "Source metadata changed during import: {}",
            original.name
        );
    }
    let report = ImportReport {
        format_version: 1,
        source: source.to_string_lossy().into_owned(),
        modules: records,
        excluded,
        protocol_builtins: builtins,
        source_changed: false,
    };
    write(
        &staging.path().join("import-report.json"),
        &serde_json::to_vec_pretty(&report)?,
    )?;
    ensure!(
        !destination.try_exists()?,
        "Destination was created during import"
    );
    fs::rename(staging.path(), destination)?;
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn source(root: &Path) {
        fs::create_dir_all(root.join("mods/modified-camera")).unwrap();
        fs::create_dir_all(root.join("data")).unwrap();
        fs::write(
            root.join("mods/modified-camera/module.json"),
            r#"{"name":"camera-control","options":{"settingsFile":"config.json"}}"#,
        )
        .unwrap();
        fs::write(
            root.join("mods/modified-camera/index.js"),
            "modified camera",
        )
        .unwrap();
        fs::write(
            root.join("mods/modified-camera/config.json"),
            r#"{"version":2,"data":{"custom":"keep"}}"#,
        )
        .unwrap();
        fs::create_dir_all(root.join("mods/Ping/libs/user_plugins")).unwrap();
        fs::write(
            root.join("mods/Ping/module.json"),
            r#"{"name":"ping-remover-legacy"}"#,
        )
        .unwrap();
        fs::write(
            root.join("mods/Ping/libs/user_plugins/lancer.js"),
            "preserve source reference",
        )
        .unwrap();
        fs::write(
            root.join("mods/Ping/config.json"),
            r#"{"custom":"BI/-9007199254740993"}"#,
        )
        .unwrap();
        fs::create_dir_all(root.join("mods/renamed-excluded")).unwrap();
        fs::write(
            root.join("mods/renamed-excluded/module.json"),
            r#"{"name":"Skill-Emulator"}"#,
        )
        .unwrap();
        fs::write(root.join("mods/renamed-excluded/index.js"), "excluded").unwrap();
        fs::write(
            root.join("data/data.json"),
            r#"{"maps":{"1":{"S_PING":1}},"protocol":{}}"#,
        )
        .unwrap();
        let padding = root.join("node_modules/tera-network-proxy/lib/connection/integrity/data");
        fs::create_dir_all(&padding).unwrap();
        fs::write(padding.join("padding.json"), "{}").unwrap();
    }
    #[test]
    fn import_accounts_for_unported_plugins_flags_and_settings_without_executable_files() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("source");
        source(&root);
        let destination = temp.path().join("native");
        let report = import_profile(&root, &destination, 1, 100, 0).unwrap();
        assert_eq!(report.modules.len(), 2);
        assert_eq!(report.excluded, ["skill-emulator"]);
        let profile = Profile::load(&destination).unwrap();
        assert!(profile.ensure_startable().is_err());
        assert!(!profile.camera_enabled);
        assert!(profile
            .modules
            .iter()
            .all(|module| module.implementation == "needs-porting"));
        assert_eq!(
            fs::read_to_string(destination.join("modules/ping-remover-legacy/config.json"))
                .unwrap(),
            r#"{"custom":"BI/-9007199254740993"}"#
        );
        assert!(report
            .modules
            .iter()
            .find(|module| module.id == "ping-remover-legacy")
            .unwrap()
            .files
            .iter()
            .any(|file| file.path == "libs/user_plugins/lancer.js"
                && file.disposition == "requires-port"));
        assert!(files(&destination)
            .unwrap()
            .iter()
            .all(
                |path| path.extension().is_none_or(|extension| extension != "js"
                    && extension != "exe"
                    && extension != "dll")
            ));
        assert!(!destination.join("node_modules").exists());
        assert!(!destination.join("modules/skill-emulator").exists());
        assert_eq!(
            fs::read_to_string(root.join("mods/modified-camera/index.js")).unwrap(),
            "modified camera"
        );
        assert!(import_profile(&root, &destination, 1, 100, 0).is_err());
    }
    #[test]
    fn an_old_tcc_becomes_the_rust_one_with_its_settings() {
        let temp = tempfile::tempdir().unwrap();
        let old = temp.path().join("TCC");
        for (file, text) in [
            ("module.json", r#"{"name":"TCC","author":"Foglio","options":{"cliName":"TCC"}}"#), ("index.js", "exports.x = 1"), ("TCC.exe", "MZ"),
            ("tcc-settings.json", r#"{"FlightGaugeWindowSettings":{"Enabled":false}}"#), ("resources/config/skills/warrior-skills.json", "{}"),
            ("resources/data/items/items-EU-EN.tsv", "1\ta"), ("client/gpk/x64/S1UI_Chat2.gpk", "x"),
        ] {
            write(&old.join(file), text.as_bytes()).unwrap();
        }
        let root = temp.path().join("profile");
        crate::profile::init_demo(&root).unwrap();
        let mut profile = crate::profile::Profile::load(&root).unwrap();
        let shipped: crate::profile::Profile = serde_json::from_str(include_str!("../../release/defaults/profile.json")).unwrap();
        profile.modules = shipped.modules.into_iter().filter(|module| module.id == "tera-game-state").collect();
        profile.modules[0].dependencies.clear();
        fs::write(root.join("profile.json"), serde_json::to_vec(&profile).unwrap()).unwrap();
        let (id, details) = install_local_native(&root, &old).unwrap();
        assert_eq!((id.as_str(), details.name.as_str()), ("tcc", "TCC"));
        let new = root.join("modules/tcc");
        assert_eq!(fs::read_to_string(new.join("tcc-settings.json")).unwrap(), fs::read_to_string(old.join("tcc-settings.json")).unwrap());
        assert!(new.join("resources/config/skills/warrior-skills.json").is_file());
        for left in ["TCC.exe", "index.js", "resources/data/items/items-EU-EN.tsv", "client"] {
            assert!(!new.join(left).exists(), "{left}");
        }
        let profile = crate::profile::Profile::load(&root).unwrap();
        assert_eq!(profile.modules.iter().find(|module| module.id == "tcc").unwrap().implementation, "native-fixture");
    }

    #[test]
    fn failed_import_preserves_source_and_does_not_publish_or_create_source_subdirectories() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("source");
        source(&root);
        assert!(import_profile(&root, &root.join("nested/new/profile"), 1, 100, 0).is_err());
        assert!(!root.join("nested").exists());
        let data = r#"{"maps":{"1":{"S_PING":1}},"protocol":{"unknown.1.js":"YWxlcnQoMSk="}}"#;
        fs::write(root.join("data/data.json"), data).unwrap();
        let destination = temp.path().join("native");
        assert!(import_profile(&root, &destination, 1, 100, 0).is_err());
        assert!(!destination.exists());
        assert_eq!(
            fs::read_to_string(root.join("data/data.json")).unwrap(),
            data
        );
        assert_eq!(fs::read_dir(temp.path()).unwrap().count(), 1);
    }
    #[test]
    fn old_achievement_tracker_folder_gets_settings_and_a_name() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("source");
        source(&root);
        let tracker = root.join("mods/achievement-tracker");
        fs::create_dir_all(&tracker).unwrap();
        fs::write(tracker.join("module.json"), r#"{"name":"achievement-tracker","author":"Memenymous","options":{"reloadable":true}}"#).unwrap();
        fs::write(tracker.join("index.js"), "tracker").unwrap();
        let destination = temp.path().join("native");
        import_profile(&root, &destination, 1, 100, 0).unwrap();
        let modules = destination.join("modules");
        let saved: Value = serde_json::from_slice(&fs::read(modules.join("achievement-tracker/config.json")).unwrap()).unwrap();
        assert_eq!(saved, json!({"version":1,"data":{"enabled":true,"screen":true,"chat":true}}));
        let profile = Profile::load(&destination).unwrap();
        let entry = profile.modules.iter().find(|module| module.id == "achievement-tracker").unwrap();
        assert!(entry.enabled && entry.reloadable);
        assert_eq!(entry.command_prefix, "achievement-tracker");
        let catalog = crate::desktop::catalog(&destination, &profile.modules).unwrap();
        let shown = &catalog["achievement-tracker"];
        assert_eq!((shown.name.as_str(), shown.author.as_str(), shown.settings), ("Achievement Tracker", "Memenymous", true));
        // The switch in My Mods works even if the file is lost.
        fs::remove_file(modules.join("achievement-tracker/config.json")).unwrap();
        assert_eq!(crate::frontend::saved_features::setting(&modules, "achievement-tracker"), Some(true));
    }
    #[test]
    fn an_added_mod_turns_on_what_it_needs() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("native");
        crate::profile::init_demo(&root).unwrap();
        let mut profile = Profile::load(&root).unwrap();
        let shipped: Profile = serde_json::from_str(include_str!("../../release/defaults/profile.json")).unwrap();
        profile.modules = shipped.modules.into_iter().filter(|module| module.id != crate::tcc::ID).collect();
        // As if everything was off, even what cannot be turned off by hand.
        profile.modules.iter_mut().for_each(|module| module.enabled = false);
        crate::desktop::write_json(&root.join("profile.json"), &profile).unwrap();
        let old = temp.path().join("TCC");
        fs::create_dir_all(&old).unwrap();
        fs::write(old.join("module.json"), r#"{"name":"tcc","author":"Foglio","options":{}}"#).unwrap();
        fs::write(old.join("index.js"), "tcc").unwrap();
        let (id, _) = install_local_native(&root, &old).unwrap();
        let now = Profile::load(&root).unwrap();
        now.ensure_startable().unwrap();
        let on = now.modules.iter().filter(|module| module.enabled).map(|module| module.id.as_str()).collect::<Vec<_>>();
        assert_eq!(on, ["tera-game-state", id.as_str()]);
    }
    #[test]
    fn original_lotus_cycle_download_installs_as_native_port_requiring_game_state() {
        let Some(reference) = crate::test_env::docs_path("lotus-cycle-reference-1.0.8") else {
            return;
        };
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("lotus-cycle-main");
        for file in files(&reference).unwrap() {
            write(
                &source.join(file.strip_prefix(&reference).unwrap()),
                &fs::read(&file).unwrap(),
            )
            .unwrap();
        }
        let root = temp.path().join("native");
        crate::profile::init_demo(&root).unwrap();
        let error = install_local_native(&root, &source).unwrap_err().to_string();
        assert!(error.contains("requires enabled native module tera-game-state"), "{error}");
        assert!(!root.join("modules/lotus-cycle").exists());
        let mut profile = Profile::load(&root).unwrap();
        profile.modules.push(Module {
            id: "tera-game-state".into(),
            enabled: true,
            implementation: "native-fixture".into(),
            source_hash: String::new(),
            settings_hash: String::new(),
            dependencies: vec![],
            conflicts: vec![],
            reason: String::new(),
            command_prefix: "tera-game-state".into(),
            reloadable: false,
        });
        crate::desktop::write_json(&root.join("profile.json"), &profile).unwrap();
        let (id, _) = install_local_native(&root, &source).unwrap();
        assert_eq!(id, "lotus-cycle");
        let profile = Profile::load(&root).unwrap();
        let entry = profile.modules.iter().find(|module| module.id == "lotus-cycle").unwrap();
        assert_eq!(entry.implementation, "native-fixture");
        assert_eq!(entry.dependencies, ["tera-game-state"]);
        assert_eq!(entry.command_prefix, "Lotus Cycle");
        profile.ensure_startable().unwrap();
        let installed = root.join("modules/lotus-cycle");
        assert_eq!(
            fs::read(installed.join("config.json")).unwrap(),
            fs::read(reference.join("config.json")).unwrap()
        );
        assert!(files(&installed).unwrap().iter().all(|path| path
            .extension()
            .is_none_or(|extension| !matches!(
                extension.to_str(),
                Some("js" | "cjs" | "mjs" | "node")
            ))));
    }
    #[test]
    fn cute_ninja_folder_installs_as_ninja_skill_effects() {
        let Some(reference) = crate::test_env::docs_path("ninja-skill-effects-reference-17.0.0") else {
            return;
        };
        let Some(anchor) = crate::test_env::docs_path("ninja-skill-effects-parity-13.0.0/S1UI_CardComposeWindow.gpk") else {
            return;
        };
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("cute-ninja");
        for file in files(&reference).unwrap() {
            write(&source.join(file.strip_prefix(&reference).unwrap()), &fs::read(&file).unwrap()).unwrap();
        }
        // The original writes these while it runs; they are not code and are not copied.
        write(&source.join("launch.log"), b"2026-12-17T09:28:37.008Z cute-ninja 17.0.0 loaded.\n").unwrap();
        write(&source.join("data/selected.gpk"), b"selected colors").unwrap();
        write(&source.join("data/selected.gpk.0123456789abcdef"), b"interrupted").unwrap();
        // The session map anchor comes from Instant Everything next to it.
        write(&temp.path().join("instant-everything/client/S1UI_CardComposeWindow.gpk"), &fs::read(&anchor).unwrap()).unwrap();
        let root = temp.path().join("native");
        crate::profile::init_demo(&root).unwrap();
        let (id, detail) = install_local_native(&root, &source).unwrap();
        assert_eq!(id, "ninja-skill-effects");
        assert_eq!((detail.name.as_str(), detail.version.as_str()), ("Ninja Skill Effects", "17.0.0"));
        let profile = Profile::load(&root).unwrap();
        let entry = profile.modules.iter().find(|module| module.id == id).unwrap();
        assert!(entry.enabled);
        assert_eq!(entry.implementation, "native-fixture");
        assert!(entry.dependencies.is_empty());
        assert!(!entry.reloadable);
        assert_eq!(entry.command_prefix, "ninja-skill-effects");
        profile.ensure_startable().unwrap();
        let installed = root.join("modules/ninja-skill-effects");
        let mut copied: Vec<_> = files(&installed).unwrap().iter()
            .map(|path| path.strip_prefix(&installed).unwrap().to_string_lossy().replace('\\', "/")).collect();
        copied.sort();
        assert_eq!(copied, [
            "README.md",
            "config.json",
            "data/NinjaSkillColors.gpk",
            "data/S1UI_CardComposeWindow.gpk",
            "data/extra.bin",
            "data/palette.json",
            "data/routes.json",
        ]);
        assert_eq!(fs::read(installed.join("data/S1UI_CardComposeWindow.gpk")).unwrap(), fs::read(&anchor).unwrap());
        for file in ["config.json", "data/NinjaSkillColors.gpk", "data/extra.bin", "data/palette.json", "data/routes.json"] {
            assert_eq!(fs::read(installed.join(file)).unwrap(), fs::read(reference.join(file)).unwrap(), "{file}");
        }
        assert!(crate::ninja_skill_effects::Packages::load(&root, &profile.modules).unwrap().enabled());
        // config.json opens in the settings editor.
        assert!(crate::desktop::catalog(&root, &profile.modules).unwrap()[&id].settings);
        // A changed script is not this port.
        for script in ["index.js", "lib/colors.js"] {
            let other = temp.path().join(format!("other-{}", script.replace('/', "-")));
            crate::profile::init_demo(&other).unwrap();
            let changed = temp.path().join(format!("changed-{}", script.replace('/', "-"))).join("cute-ninja");
            for file in files(&source).unwrap() {
                write(&changed.join(file.strip_prefix(&source).unwrap()), &fs::read(&file).unwrap()).unwrap();
            }
            let mut code = fs::read_to_string(changed.join(script)).unwrap();
            code.push_str("// local change\n");
            fs::write(changed.join(script), code).unwrap();
            assert!(install_local_native(&other, &changed).is_err(), "{script}");
            assert!(!other.join("modules/ninja-skill-effects").exists());
        }
    }}
