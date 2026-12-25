//! Original launcher artwork embedded in the single native executable.
use gpui::{AssetSource, SharedString};
use std::borrow::Cow;
const ASSETS: &[(&str, &[u8])] = &[
    (
        "launcher/toolbox-running.gif",
        include_bytes!("../assets/toolbox-running.gif"),
    ),
    (
        "launcher/search.svg",
        include_bytes!("../assets/search.svg"),
    ),
    (
        "launcher/folder.svg",
        include_bytes!("../assets/folder.svg"),
    ),
    (
        "launcher/chevron-down.svg",
        include_bytes!("../assets/chevron-down.svg"),
    ),
    (
        "launcher/chevron-up.svg",
        include_bytes!("../assets/chevron-up.svg"),
    ),
    ("launcher/eye.svg", include_bytes!("../assets/eye.svg")),
    ("launcher/eye-off.svg", include_bytes!("../assets/eye-off.svg")),
    (
        "launcher/toolbox.png",
        include_bytes!("../assets/toolbox.png"),
    ),
    ("launcher/log.svg", include_bytes!("../assets/log.svg")),
    ("launcher/mods.svg", include_bytes!("../assets/mods.svg")),
    (
        "launcher/settings.svg",
        include_bytes!("../assets/settings.svg"),
    ),
    (
        "launcher/shield.svg",
        include_bytes!("../assets/shield.svg"),
    ),
    (
        "launcher/status.svg",
        include_bytes!("../assets/status.svg"),
    ),
    (
        "launcher/discord.svg",
        include_bytes!("../assets/discord.svg"),
    ),
    ("launcher/save.svg", include_bytes!("../assets/save.svg")),
    ("launcher/close.svg", include_bytes!("../assets/close.svg")),
    (
        "launcher/minimize.svg",
        include_bytes!("../assets/minimize.svg"),
    ),
    (
        "launcher/maximize.svg",
        include_bytes!("../assets/maximize.svg"),
    ),
    (
        "launcher/restore.svg",
        include_bytes!("../assets/restore.svg"),
    ),
    ("launcher/play.svg", include_bytes!("../assets/play.svg")),
    ("launcher/more.svg", include_bytes!("../assets/more.svg")),
    ("launcher/copy.svg", include_bytes!("../assets/copy.svg")),
    ("launcher/trash.svg", include_bytes!("../assets/trash.svg")),
    ("launcher/lock.svg", include_bytes!("../assets/lock.svg")),
    ("launcher/plus.svg", include_bytes!("../assets/plus.svg")),
    ("launcher/stop.svg", include_bytes!("../assets/stop.svg")),
    ("launcher/check.svg", include_bytes!("../assets/check.svg")),
    ("launcher/warning.svg", include_bytes!("../assets/warning.svg")),
    ("launcher/alert.svg", include_bytes!("../assets/alert.svg")),
    ("launcher/meter.svg", include_bytes!("../assets/meter.svg")),
    ("launcher/tune.svg", include_bytes!("../assets/tune.svg")),
    ("launcher/refresh.svg", include_bytes!("../assets/refresh.svg")),
    ("launcher/download.svg", include_bytes!("../assets/download.svg")),
];
pub struct LauncherAssets {
    #[cfg(feature = "shinra-preview")]
    meter: crate::meter_assets::MeterAssets,
}
impl LauncherAssets {
    pub fn new(_root: &std::path::Path) -> Self {
        Self {
            #[cfg(feature = "shinra-preview")]
            meter: crate::meter_assets::MeterAssets::new(_root),
        }
    }
}
impl AssetSource for LauncherAssets {
    fn load(&self, path: &str) -> anyhow::Result<Option<Cow<'static, [u8]>>> {
        if let Some((_, bytes)) = ASSETS.iter().find(|(name, _)| *name == path) {
            return Ok(Some(Cow::Borrowed(*bytes)));
        }
        #[cfg(feature = "shinra-preview")]
        return self.meter.load(path);
        #[cfg(not(feature = "shinra-preview"))]
        Ok(None)
    }
    fn list(&self, path: &str) -> anyhow::Result<Vec<SharedString>> {
        let mut result: Vec<SharedString> = ASSETS
            .iter()
            .filter(|(name, _)| name.starts_with(path))
            .map(|(name, _)| (*name).into())
            .collect();
        #[cfg(feature = "shinra-preview")]
        result.extend(self.meter.list(path)?);
        Ok(result)
    }
}
