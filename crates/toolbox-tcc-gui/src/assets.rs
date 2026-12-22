//! Pictures: TCC's own (inside the program) and the game's icons (in TCC's folder).
use gpui::{AssetSource, Result, SharedString};
use std::{borrow::Cow, collections::HashMap, path::PathBuf, sync::{OnceLock, RwLock}};

include!(concat!(env!("OUT_DIR"), "/assets.rs"));

fn embedded() -> &'static HashMap<&'static str, &'static [u8]> {
    static MAP: OnceLock<HashMap<&'static str, &'static [u8]>> = OnceLock::new();
    MAP.get_or_init(|| FILES.iter().copied().collect())
}
/// Load a `tcc/...` picture. The app's own asset source asks here for those paths.
pub fn load(path: &str) -> Option<Cow<'static, [u8]>> {
    embedded().get(path.strip_prefix("tcc/")?.to_lowercase().as_str()).map(|bytes| Cow::Borrowed(*bytes))
}
/// The fonts TCC's windows use; add them to the text system once.
pub fn fonts() -> Vec<Cow<'static, [u8]>> { FILES.iter().filter(|(name, _)| name.starts_with("fonts/")).map(|(_, bytes)| Cow::Borrowed(*bytes)).collect() }

static ICONS: RwLock<Option<PathBuf>> = RwLock::new(None);
/// Where the game's icons are: `<folder>/icon_skills/name_tex.png`.
pub fn set_icon_folder(folder: Option<PathBuf>) { *ICONS.write().unwrap() = folder; }
/// The file of a game icon such as `icon_skills.rapidfire_tex`; `None` when it isn't there.
pub fn icon_file(icon: &str) -> Option<PathBuf> {
    static KNOWN: OnceLock<RwLock<HashMap<String, PathBuf>>> = OnceLock::new();
    if icon.is_empty() { return None; }
    let known = KNOWN.get_or_init(Default::default);
    if let Some(found) = known.read().unwrap().get(icon) { return Some(found.clone()); }
    // TCC's icon set has a folder per group (`icon_skills/name.png`), Shinra's has none (`icon_skills.name.png`).
    let (folder, icon_name) = (ICONS.read().unwrap().clone()?, icon.to_lowercase());
    // A missing icon may still arrive with the download, so only hits are remembered.
    let file = [icon_name.replace('.', "/"), icon_name].iter().map(|name| folder.join(format!("{name}.png"))).find(|file| file.is_file())?;
    known.write().unwrap().insert(icon.to_owned(), file.clone());
    Some(file)
}

/// For tests and pictures: only TCC's own assets.
pub struct TccAssets;
impl AssetSource for TccAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> { Ok(load(path)) }
    fn list(&self, _: &str) -> Result<Vec<SharedString>> { Ok(vec![]) }
}
#[cfg(test)]
mod tests {
    #[test]
    fn icons_and_pictures_are_inside_the_program() {
        for path in ["tcc/svg/ClassArcher.svg", "tcc/svg/Close.svg", "tcc/images/moongourd.png", "tcc/images/Icon_Laurels/gold_kr.png"] {
            assert!(super::load(path).is_some(), "{path}");
        }
        assert_eq!(super::fonts().len(), 2);
    }
}
