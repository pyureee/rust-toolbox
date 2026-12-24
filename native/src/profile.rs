use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{
    fs,
    net::SocketAddr,
    path::{Path, PathBuf},
};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Module {
    pub id: String,
    pub enabled: bool,
    pub implementation: String,
    pub source_hash: String,
    pub settings_hash: String,
    pub dependencies: Vec<String>,
    pub conflicts: Vec<String>,
    pub reason: String,
    #[serde(default)]
    pub command_prefix: String,
    #[serde(default)]
    pub reloadable: bool,
}
/// The mods Toolbox can't do without. They are always there and always on, so other mods
/// can count on them.
pub const CORE: [&str; 6] =
    ["command", "tera-game-state", "library", "external-interface", "shinra-meter-asura", "bugfix"];
pub fn is_core(id: &str) -> bool {
    CORE.contains(&id)
}
impl Module {
    /// Whether this build can run the mod, so that it can be on.
    pub fn is_ported(&self) -> bool {
        (self.implementation == "native-fixture"
            || cfg!(feature = "shinra-preview") && self.id == "shinra-meter-asura" && self.implementation == "native-preview")
            && crate::ports::implemented(&self.id)
    }
}

fn camera_path() -> PathBuf {
    PathBuf::from("camera-control.json")
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Profile {
    pub format_version: u32,
    pub interface_listen: SocketAddr,
    pub protocol_version: u32,
    pub major_patch_version: u32,
    pub minor_patch_version: u32,
    pub platform: String,
    pub camera_enabled: bool,
    #[serde(default)]
    pub modules: Vec<Module>,
    #[serde(default = "camera_path")]
    pub camera_settings: PathBuf,
    #[serde(default)]
    pub check_integrity: bool,
}

impl Profile {
    pub fn load(root: &Path) -> Result<Self> {
        let profile: Self = serde_json::from_slice(&fs::read(root.join("profile.json"))?)?;
        ensure!(
            matches!(profile.format_version, 1 | 2),
            "Unsupported native profile version"
        );
        ensure!(
            profile.interface_listen.ip().is_loopback(),
            "Native development interface must use loopback"
        );
        ensure!(
            profile.protocol_version > 0
                && profile.major_patch_version > 0
                && profile.platform == "pc",
            "Invalid native protocol selection"
        );
        ensure!(
            profile
                .camera_settings
                .components()
                .all(|part| matches!(part, std::path::Component::Normal(_)))
                && !profile.camera_settings.as_os_str().is_empty(),
            "Camera settings must be relative to the native profile"
        );
        Ok(profile)
    }

    pub fn ensure_startable(&self) -> Result<()> {
        let pending: Vec<_> = self
            .modules
            .iter()
            .filter(|module| module.enabled && !module.is_ported())
            .map(|module| module.id.as_str())
            .collect();
        ensure!(
            pending.is_empty(),
            "Enabled modules still require native ports: {}",
            pending.join(", ")
        );
        for module in self.modules.iter().filter(|module| module.enabled) {
            for dependency in &module.dependencies {
                ensure!(
                    self.modules
                        .iter()
                        .any(|candidate| candidate.id == *dependency
                            && candidate.enabled
                            && candidate.implementation == "native-fixture"),
                    "{} requires enabled native module {}",
                    module.id,
                    dependency
                );
            }
            ensure!(
                !module.conflicts.iter().any(|conflict| self
                    .modules
                    .iter()
                    .any(|other| other.id == *conflict && other.enabled)),
                "Enabled module conflict for {}",
                module.id
            );
        }
        Ok(())
    }
}

/// Where an app started without `--profile` keeps its files: `profile` next to
/// it, else its own folder or the one above if they hold a profile, else a demo.
pub fn desktop_profile(parent: &Path) -> Result<PathBuf> {
    if parent.join("profile/profile.json").is_file() {
        return Ok(parent.join("profile"));
    }
    if parent.join("profile.json").is_file() || parent.join("modules").is_dir() {
        return Ok(parent.to_path_buf());
    }
    if let Some(grandparent) = parent.parent() {
        if grandparent.join("profile.json").is_file() && grandparent.join("modules").is_dir() {
            return Ok(grandparent.to_path_buf());
        }
    }
    Ok(parent.join("demo-profile"))
}

#[cfg(test)]
mod desktop_tests {
    use super::*;
    #[test]
    fn the_profile_next_to_the_app_wins_over_the_folders_and_the_demo() {
        let temp = tempfile::tempdir().unwrap();
        init_demo(&temp.path().join("demo-profile")).unwrap();
        assert_eq!(
            desktop_profile(temp.path()).unwrap(),
            temp.path().join("demo-profile")
        );
        // An app in a subfolder of an install uses that install.
        let bin = temp.path().join("bin");
        fs::create_dir_all(temp.path().join("modules")).unwrap();
        fs::copy(
            temp.path().join("demo-profile/profile.json"),
            temp.path().join("profile.json"),
        )
        .unwrap();
        assert_eq!(desktop_profile(&bin).unwrap(), temp.path());
        assert_eq!(desktop_profile(temp.path()).unwrap(), temp.path());
        init_demo(&temp.path().join("profile")).unwrap();
        assert_eq!(
            desktop_profile(temp.path()).unwrap(),
            temp.path().join("profile")
        );
    }
}

/// Self-contained synthetic profile; this never imports or alters a live game.
pub fn init_demo(destination: &Path) -> Result<()> {
    let destination = std::path::absolute(destination)?;
    let parent = destination.parent().context("Missing profile parent")?;
    ensure!(
        !destination.try_exists()?,
        "Native profile destination already exists"
    );
    fs::create_dir_all(parent)?;
    let staging = tempfile::tempdir_in(parent)?;
    fs::create_dir_all(staging.path().join("data/definitions"))?;
    let profile = Profile {
        format_version: 1,
        interface_listen: "127.0.0.1:0".parse()?,
        protocol_version: 1,
        major_patch_version: 100,
        minor_patch_version: 0,
        platform: "pc".into(),
        camera_enabled: false,
        modules: vec![],
        camera_settings: camera_path(),
        check_integrity: false,
    };
    fs::write(
        staging.path().join("profile.json"),
        serde_json::to_vec_pretty(&profile)?,
    )?;
    fs::write(
        staging.path().join("data/data.json"),
        serde_json::to_vec_pretty(&json!({"maps":{"1":{
            "S_PING":1,"C_PONG":2,"VALUE":3,"S_LOGIN":4,"S_LOAD_TOPO":5,"S_SPAWN_ME":6,
            "S_STEER_DEBUG_COMMAND":7,"S_DUNGEON_CAMERA_SET":8,
            "S_JOIN_PRIVATE_CHANNEL":9,"C_LEAVE_PRIVATE_CHANNEL":10,"C_REQUEST_PRIVATE_CHANNEL_INFO":11,
            "S_REQUEST_PRIVATE_CHANNEL_INFO":12,"C_CHAT":13,"C_WHISPER":14,"S_PRIVATE_CHAT":15
        }}}))?,
    )?;
    for (name, source) in [
        ("S_PING", ""),
        ("C_PONG", ""),
        ("VALUE", "uint32 value"),
        ("S_LOGIN", ""),
        ("S_LOAD_TOPO", ""),
        ("S_SPAWN_ME", ""),
        ("S_STEER_DEBUG_COMMAND", "string command"),
        (
            "S_DUNGEON_CAMERA_SET",
            "bool enabled\nuint32 default\nuint32 max",
        ),
    ] {
        fs::write(
            staging
                .path()
                .join(format!("data/definitions/{name}.1.def")),
            source,
        )?;
    }
    // The chat, so that mods can run in it.
    for (name, source) in [
        ("S_JOIN_PRIVATE_CHANNEL.2", "int32 index\nint32 channelId\narray<uint32> unk\nstring name"),
        ("C_LEAVE_PRIVATE_CHANNEL.1", "uint16 index"),
        ("C_REQUEST_PRIVATE_CHANNEL_INFO.2", "int32 channelId"),
        ("S_REQUEST_PRIVATE_CHANNEL_INFO.2", "bool owner\nuint16 password\narray<uint32> members\narray<uint32> friends"),
        ("C_CHAT.1", "uint32 channel\nstring message"),
        ("C_WHISPER.1", "string target\nstring message"),
        ("S_PRIVATE_CHAT.1", "uint32 channel\nuint64 authorID\nstring authorName\nstring message"),
    ] {
        fs::write(staging.path().join(format!("data/definitions/{name}.def")), source)?;
    }
    // No replacement of existing profiles, even if another initializer raced us.
    ensure!(
        !destination.try_exists()?,
        "Native profile destination was created during initialization"
    );
    fs::rename(staging.path(), &destination)?;
    Ok(())
}
