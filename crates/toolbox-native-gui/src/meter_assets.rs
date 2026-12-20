//! Original Asura geometry decoded at development time; embedded in the Rust exe.
use std::{
    borrow::Cow,
    path::{Path, PathBuf},
};
include!(concat!(env!("OUT_DIR"), "/shinra_icons.rs"));
pub struct MeterAssets {
    root: PathBuf,
}
impl MeterAssets {
    pub fn new(profile: &Path) -> Self {
        Self {
            root: profile.join("modules/shinra-meter-asura/resources"),
        }
    }
}
impl gpui::AssetSource for MeterAssets {
    fn load(&self, path: &str) -> anyhow::Result<Option<Cow<'static, [u8]>>> {
        if let Some(relative) = path.strip_prefix("shinra/") {
            let Some((folder, file)) = relative.split_once('/') else {
                return Ok(None);
            };
            if !matches!(folder, "icons" | "img")
                || file.is_empty()
                || file.contains(['/', '\\'])
                || file.starts_with('.')
            {
                return Ok(None);
            }
            let target = self.root.join(folder).join(file);
            return match std::fs::read(target) {
                Ok(bytes) => Ok(Some(Cow::Owned(bytes))),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
                Err(error) => Err(error.into()),
            };
        }
        Ok(ICONS
            .iter()
            .find(|(name, _)| *name == path)
            .map(|(_, bytes)| Cow::Borrowed(*bytes)))
    }
    fn list(&self, path: &str) -> anyhow::Result<Vec<gpui::SharedString>> {
        Ok(ICONS
            .iter()
            .filter(|(name, _)| name.starts_with(path))
            .map(|(name, _)| (*name).into())
            .collect())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use gpui::AssetSource;
    #[test]
    fn original_raster_assets_are_loaded_verbatim_and_paths_stay_in_the_asset_folder() {
        let mut temp_dir = None;
        let root = match toolbox_native::test_env::meter_parity_stage() {
            Some(dir) => dir,
            None => {
                let dir = std::env::temp_dir().join(format!(
                    "rtb-meter-assets-test-{}-{}",
                    std::process::id(),
                    std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .unwrap()
                        .as_nanos()
                ));
                let icon = dir.join(
                    "modules/shinra-meter-asura/resources/icons/icon_skills.screwthrough_tex.png",
                );
                std::fs::create_dir_all(icon.parent().unwrap()).unwrap();
                std::fs::write(&icon, b"\x89PNG\r\n\x1a\n").unwrap();
                temp_dir = Some(dir.clone());
                dir
            }
        };
        let source = MeterAssets::new(&root);
        let image = source
            .load("shinra/icons/icon_skills.screwthrough_tex.png")
            .unwrap()
            .unwrap();
        assert_eq!(
            image.as_ref(),
            std::fs::read(root.join(
                "modules/shinra-meter-asura/resources/icons/icon_skills.screwthrough_tex.png"
            ))
            .unwrap()
        );
        assert!(image.starts_with(b"\x89PNG\r\n\x1a\n"));
        assert!(source
            .load("shinra/icons/../config.json")
            .unwrap()
            .is_none());
        assert!(source.load("shinra/img/..\\config.json").unwrap().is_none());
        if let Some(dir) = temp_dir {
            let _ = std::fs::remove_dir_all(dir);
        }
    }
}
