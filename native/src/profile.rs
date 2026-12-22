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

/// The bare dist executable follows the packaged game profile, rather than
/// accidentally opening an old synthetic demo. A package-local profile wins.
pub fn desktop_profile(parent: &Path) -> Result<PathBuf> {
    if parent.join("profile/profile.json").is_file() {
        return Ok(parent.join("profile"));
    }
    let pointer = parent.join("latest-native-test-package.txt");
    if pointer.try_exists()? {
        let folder = fs::read_to_string(&pointer)?;
        let folder = Path::new(folder.trim());
        let mut parts = folder.components();
        ensure!(
            matches!(parts.next(), Some(std::path::Component::Normal(_))) && parts.next().is_none(),
            "Invalid native package pointer {}",
            pointer.display()
        );
        let profile = parent.join(folder).join("profile");
        ensure!(
            profile.join("profile.json").is_file(),
            "Packaged native profile is missing: {}",
            profile.display()
        );
        return Ok(profile);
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
    fn bare_executable_resolves_game_package_before_existing_demo() {
        let temp = tempfile::tempdir().unwrap();
        init_demo(&temp.path().join("demo-profile")).unwrap();
        assert_eq!(
            desktop_profile(temp.path()).unwrap(),
            temp.path().join("demo-profile")
        );
        init_demo(&temp.path().join("release/profile")).unwrap();
        fs::write(
            temp.path().join("latest-native-test-package.txt"),
            "release\r\n",
        )
        .unwrap();
        assert_eq!(
            desktop_profile(temp.path()).unwrap(),
            temp.path().join("release/profile")
        );
        fs::write(
            temp.path().join("latest-native-test-package.txt"),
            "../elsewhere",
        )
        .unwrap();
        assert!(desktop_profile(temp.path()).is_err());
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
        camera_enabled: true,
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
            "S_STEER_DEBUG_COMMAND":7,"S_DUNGEON_CAMERA_SET":8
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
    // No replacement of existing profiles, even if another initializer raced us.
    ensure!(
        !destination.try_exists()?,
        "Native profile destination was created during initialization"
    );
    fs::rename(staging.path(), &destination)?;
    Ok(())
}
