//! Original launcher artwork embedded in the single native executable.
use gpui::{AssetSource, SharedString};
use std::borrow::Cow;
const ASSETS: &[(&str, &[u8])] = &[
    ("slate/keys.png", include_bytes!("../assets/slate/keys.png")),
    (
        "launcher/search.svg",
        include_bytes!("../assets/search.svg"),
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
    ("launcher/save.svg", include_bytes!("../assets/save.svg")),
    ("launcher/close.svg", include_bytes!("../assets/close.svg")),
    (
        "launcher/minimize.svg",
        include_bytes!("../assets/minimize.svg"),
    ),
    ("launcher/play.svg", include_bytes!("../assets/play.svg")),
    ("launcher/copy.svg", include_bytes!("../assets/copy.svg")),
    ("launcher/trash.svg", include_bytes!("../assets/trash.svg")),
    ("launcher/plus.svg", include_bytes!("../assets/plus.svg")),
    ("launcher/check.svg", include_bytes!("../assets/check.svg")),
    ("launcher/warning.svg", include_bytes!("../assets/warning.svg")),
    ("launcher/alert.svg", include_bytes!("../assets/alert.svg")),
];
/// The one-colored pictures of the launcher, drawn in the color they are given.
macro_rules! slate {
    ($($name:literal),* $(,)?) => {
        &[$((concat!("slate/", $name, ".svg"), include_bytes!(concat!("../assets/slate/", $name, ".svg")))),*]
    };
}
const SLATE: &[(&str, &[u8])] = slate![
    "activity",
    "alert",
    "arrow-down",
    "arrow-left",
    "ban",
    "bell",
    "book",
    "boxes",
    "camera",
    "candles",
    "chart",
    "check",
    "chevron-down",
    "chevron-right",
    "chevron-up",
    "clock",
    "close",
    "coins",
    "combine",
    "copy",
    "crosshair",
    "download",
    "flag",
    "flask",
    "folder",
    "gauge",
    "gear-hub",
    "gear-rings",
    "gear-star",
    "gear-teeth",
    "info",
    "keyboard",
    "landmark",
    "languages",
    "layers",
    "lock",
    "memory",
    "messages",
    "minus",
    "moon",
    "package-open",
    "package",
    "palette",
    "paw",
    "pin",
    "play",
    "plus",
    "refresh",
    "repeat",
    "reset",
    "restore",
    "ripples",
    "search",
    "settings",
    "shield",
    "shuriken",
    "signal",
    "skip",
    "skull",
    "sliders",
    "snowflake",
    "square",
    "stop",
    "sun",
    "swords",
    "terminal-box",
    "terminal",
    "trash",
    "trophy",
    "undo",
    "users",
    "window",
    "wine",
    "wrench",
    "zap",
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
        if let Some((_, bytes)) = ASSETS.iter().chain(SLATE).find(|(name, _)| *name == path) {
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
            .chain(SLATE)
            .filter(|(name, _)| name.starts_with(path))
            .map(|(name, _)| (*name).into())
            .collect();
        #[cfg(feature = "shinra-preview")]
        result.extend(self.meter.list(path)?);
        Ok(result)
    }
}
