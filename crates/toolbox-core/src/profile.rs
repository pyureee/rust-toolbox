use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct GuiConfig {
    pub enabled: bool,
    pub theme: String,
    pub autostart: bool,
    pub logtimes: bool,
    pub width: u32,
    pub height: u32,
    pub maximized: bool,
    pub loghtml: bool,
    #[serde(default = "default_true")]
    pub cleanstart: bool,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

fn default_true() -> bool {
    true
}

impl Default for GuiConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            theme: "dark".to_string(),
            autostart: false,
            logtimes: true,
            width: 1300,
            height: 710,
            maximized: false,
            loghtml: false,
            cleanstart: true,
            extra: Map::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct ToolboxConfig {
    pub version: u32,
    pub branch: String,
    pub uilanguage: String,
    pub devmode: bool,
    pub noslstags: bool,
    pub noserverautojoin: bool,
    #[serde(default)]
    pub gui: GuiConfig,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl Default for ToolboxConfig {
    fn default() -> Self {
        Self {
            version: 1,
            branch: "beta".to_string(),
            uilanguage: "en".to_string(),
            devmode: false,
            noslstags: false,
            noserverautojoin: false,
            gui: GuiConfig::default(),
            extra: Map::new(),
        }
    }
}

/// The same look as a new install has in the launcher.
const DEFAULT_COLOR: &str = "#333230";
const DEFAULT_TRANSPARENCY: u8 = 0;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AppearanceSettings {
    #[serde(rename = "themeColor")]
    pub theme_color: Option<String>,
    pub transparency: u8,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl Default for AppearanceSettings {
    fn default() -> Self {
        Self {
            theme_color: Some(DEFAULT_COLOR.to_string()),
            transparency: DEFAULT_TRANSPARENCY,
            extra: Map::new(),
        }
    }
}

impl AppearanceSettings {
    /// Maps the transparency slider [0..=100] to background alpha [1.0..=0.0].
    /// Slider 37 -> alpha 0.63.
    pub fn background_alpha(&self) -> f32 {
        (1.0 - (self.transparency as f32 / 100.0)).clamp(0.0, 1.0)
    }

    pub fn rgb_color(&self, dark_theme: bool) -> (u8, u8, u8) {
        let hex =
            self.theme_color
                .as_deref()
                .unwrap_or(if dark_theme { DEFAULT_COLOR } else { "#C5CBD2" });
        let clean = hex.trim_start_matches('#');
        if clean.len() == 6 {
            let r = u8::from_str_radix(&clean[0..2], 16).unwrap_or(0);
            let g = u8::from_str_radix(&clean[2..4], 16).unwrap_or(0);
            let b = u8::from_str_radix(&clean[4..6], 16).unwrap_or(0);
            (r, g, b)
        } else {
            (0, 0, 0)
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CustomUiSettings {
    #[serde(default)]
    pub appearance: AppearanceSettings,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl Default for CustomUiSettings {
    fn default() -> Self {
        Self {
            appearance: AppearanceSettings::default(),
            extra: Map::new(),
        }
    }
}

pub fn load_toolbox_config(profile_root: &Path) -> Result<(ToolboxConfig, bool)> {
    let config_path = profile_root.join("config.json");
    if !config_path.exists() {
        return Ok((ToolboxConfig::default(), false));
    }
    let raw = match fs::read_to_string(&config_path) {
        Ok(s) => s,
        Err(_) => return Ok((ToolboxConfig::default(), true)),
    };
    match serde_json::from_str::<ToolboxConfig>(&raw) {
        Ok(mut cfg) => {
            if cfg.gui.width < 1300 {
                cfg.gui.width = 1300;
            }
            if cfg.gui.height < 710 {
                cfg.gui.height = 710;
            }
            if matches!(
                cfg.gui.theme.as_str(),
                "classic-white" | "classic-pink" | "white" | "pink"
            ) {
                cfg.gui.theme = "light".to_string();
            } else if matches!(cfg.gui.theme.as_str(), "classic-black" | "black" | "grey") {
                cfg.gui.theme = "dark".to_string();
            }
            Ok((cfg, false))
        }
        Err(_) => Ok((ToolboxConfig::default(), true)),
    }
}

pub fn save_toolbox_config(profile_root: &Path, config: &ToolboxConfig) -> Result<()> {
    let config_path = profile_root.join("config.json");
    let mut buf = Vec::new();
    let formatter = serde_json::ser::PrettyFormatter::with_indent(b"    ");
    let mut ser = serde_json::Serializer::with_formatter(&mut buf, formatter);
    config.serialize(&mut ser)?;
    atomic_write(&config_path, &buf)?;
    Ok(())
}

pub fn load_custom_ui_settings(profile_root: &Path) -> CustomUiSettings {
    let path = profile_root.join("custom-ui-settings.json");
    if let Ok(raw) = fs::read_to_string(&path) {
        if let Ok(mut parsed) = serde_json::from_str::<CustomUiSettings>(&raw) {
            if parsed.appearance.transparency > 100 {
                parsed.appearance.transparency = DEFAULT_TRANSPARENCY;
            }
            if let Some(color) = &parsed.appearance.theme_color {
                let valid = color.len() == 7
                    && color.starts_with('#')
                    && color[1..].chars().all(|c| c.is_ascii_hexdigit());
                if !valid {
                    parsed.appearance.theme_color = Some(DEFAULT_COLOR.to_string());
                } else {
                    parsed.appearance.theme_color = Some(color.to_uppercase());
                }
            }
            return parsed;
        }
    }
    CustomUiSettings::default()
}

pub fn save_custom_ui_settings(profile_root: &Path, settings: &CustomUiSettings) -> Result<()> {
    let path = profile_root.join("custom-ui-settings.json");
    let mut json = serde_json::to_string_pretty(settings)?;
    json.push('\n');
    atomic_write(&path, json.as_bytes())?;
    Ok(())
}

pub(crate) fn atomic_write(path: &Path, bytes: &[u8]) -> Result<()> {
    let mut file =
        tempfile::NamedTempFile::new_in(path.parent().context("Missing parent directory")?)?;
    file.write_all(bytes)?;
    file.as_file().sync_all()?;
    file.persist(path)
        .with_context(|| format!("Saving {}", path.display()))?;
    Ok(())
}

pub fn normalize_windows_path(p: &Path) -> PathBuf {
    let abs = if p.is_absolute() {
        p.to_path_buf()
    } else {
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join(p)
    };
    if let Ok(canon) = fs::canonicalize(&abs) {
        let s = canon.to_string_lossy();
        if let Some(share) = s.strip_prefix(r"\\?\UNC\") {
            return PathBuf::from(format!(r"\\{}", share));
        }
        if let Some(stripped) = s.strip_prefix(r"\\?\") {
            return PathBuf::from(stripped);
        }
        return canon;
    }
    abs
}

pub fn resolve_profile_dir(arg_profile: Option<&Path>) -> PathBuf {
    if let Some(p) = arg_profile {
        return normalize_windows_path(p);
    }
    let binary = std::env::current_exe().ok();
    let dir = binary
        .as_deref()
        .and_then(Path::parent)
        .unwrap_or(Path::new("."));
    let portable = dir.join("profile");
    for candidate in [
        portable.clone(),
        PathBuf::from("local/test"),
        dir.join("local/test"),
        dir.join("../local/test"),
        dir.join("../../local/test"),
    ] {
        if candidate.join("mods").is_dir() {
            return normalize_windows_path(&candidate);
        }
    }
    normalize_windows_path(&portable)
}

/// Keep the existing meter's own startup update check disabled in this profile.
pub(crate) fn disable_shinra_auto_update(profile: &Path) -> Result<usize> {
    let mods = profile.join("mods");
    let Some(meter) = crate::catalog::list_module_infos(&mods)
        .into_iter()
        .find(|info| info.name == "shinra-meter-asura")
    else {
        return Ok(0);
    };
    let mut changed = 0;
    for filename in ["window.xml", "window_backup.xml"] {
        let file = Path::new(&meter.path)
            .join("resources/config")
            .join(filename);
        let contents = match fs::read_to_string(&file) {
            Ok(contents) => contents,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error).with_context(|| format!("Reading {}", file.display())),
        };
        // The meter deserializes a single <window> element. Some existing files
        // retain stale bytes after it. Accept the same complete first document
        // without discarding those bytes or hiding malformed settings within it.
        let document = roxmltree::Document::parse(&contents)
            .or_else(|original| {
                contents
                    .match_indices("</window>")
                    .find_map(|(offset, closing)| {
                        let document =
                            roxmltree::Document::parse(&contents[..offset + closing.len()]).ok()?;
                        document
                            .root_element()
                            .has_tag_name("window")
                            .then_some(document)
                    })
                    .ok_or(original)
            })
            .with_context(|| format!("Parsing {}", file.display()))?;
        let flags: Vec<_> = document
            .root_element()
            .children()
            .filter(|node| node.has_tag_name("autoupdate"))
            .collect();
        anyhow::ensure!(
            flags.len() <= 1,
            "Multiple auto-update settings in {}",
            file.display()
        );
        let Some(flag) = flags.first() else { continue };
        let values: Vec<_> = flag
            .children()
            .filter(|child| child.is_text() && !child.text().unwrap_or("").trim().is_empty())
            .collect();
        anyhow::ensure!(
            values.len() == 1,
            "Invalid auto-update value in {}",
            file.display()
        );
        let text = values[0];
        let value = text.text().unwrap_or("").trim();
        if value.eq_ignore_ascii_case("false") || value == "0" {
            continue;
        }
        anyhow::ensure!(
            value.eq_ignore_ascii_case("true") || value == "1",
            "Invalid auto-update setting in {}",
            file.display()
        );
        let mut next = contents.clone();
        next.replace_range(text.range(), "false");
        atomic_write(&file, next.as_bytes())?;
        changed += 1;
    }
    Ok(changed)
}

/// Stage a complete Toolbox installation on the destination volume, then publish it in one rename.
pub fn import_profile(source: &Path, destination: &Path) -> Result<()> {
    use anyhow::ensure;
    let source = fs::canonicalize(source).context("Locating import source")?;
    ensure!(
        source.join("mods").is_dir() && source.join("data/data.json").is_file(),
        "Choose a Toolbox installation with mods and data/data.json"
    );
    let destination = std::path::absolute(destination)?;
    let parent = destination
        .parent()
        .context("Choose a destination folder")?;
    let parent = fs::canonicalize(parent).context("The destination parent directory must exist")?;
    let destination = parent.join(
        destination
            .file_name()
            .context("Missing destination folder name")?,
    );
    ensure!(
        !parent.starts_with(&source),
        "Choose a destination outside the source profile"
    );
    ensure!(
        !destination.try_exists()?,
        "Destination already exists: {}",
        destination.display()
    );
    let staging = tempfile::Builder::new()
        .prefix(".toolbox-import-")
        .tempdir_in(&parent)?;
    copy_tree(&source, staging.path(), true, false)?;
    disable_shinra_auto_update(staging.path())?;
    ensure!(
        !destination.try_exists()?,
        "Destination was created during import"
    );
    fs::rename(staging.path(), &destination).context("Publishing imported profile")?;
    Ok(())
}

pub(crate) fn copy_tree(
    from: &Path,
    to: &Path,
    root: bool,
    exclude_skill_emulator: bool,
) -> Result<usize> {
    use anyhow::bail;
    let mut copied_files = 0;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let name = entry.file_name();
        if root
            && (name == "userData"
                || name == ".toolbox-rust-compat"
                || name == ".toolbox-rust-state"
                || name.to_string_lossy().starts_with(".toolbox-probe-"))
        {
            continue;
        }
        let ty = entry.file_type()?;
        let path = entry.path();
        if exclude_skill_emulator && ty.is_dir() {
            let folder_matches = name
                .to_string_lossy()
                .eq_ignore_ascii_case("skill-emulator");
            let module_matches = fs::read(path.join("module.json"))
                .ok()
                .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
                .and_then(|value| value.get("name").and_then(Value::as_str).map(str::to_owned))
                .is_some_and(|id| id.eq_ignore_ascii_case("skill-emulator"));
            if folder_matches || module_matches {
                continue;
            }
        }
        let is_mods_folder = root && name.to_string_lossy().eq_ignore_ascii_case("mods");
        let target = to.join(name);
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            if fs::symlink_metadata(&path)?.file_attributes() & 0x400 != 0 {
                bail!(
                    "Import needs a regular source file or directory at {}",
                    path.display()
                );
            }
        }
        if ty.is_dir() {
            fs::create_dir(&target)?;
            copied_files += copy_tree(&path, &target, false, is_mods_folder)?;
        } else if ty.is_file() {
            fs::copy(&path, &target).with_context(|| format!("Copying {}", path.display()))?;
            copied_files += 1;
        } else {
            bail!(
                "Unsupported filesystem entry in profile: {}",
                path.display()
            );
        }
    }
    Ok(copied_files)
}

pub(crate) fn lock_profile(profile: &Path) -> Result<fs::File> {
    let state = profile.join(".toolbox-rust-state");
    fs::create_dir_all(&state)?;
    let lock = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(state.join("profile.lock"))?;
    lock.try_lock()
        .context("This profile is already running or being updated")?;
    Ok(lock)
}
