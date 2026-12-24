//! Priest Colors: two looks for the Priest's skill effects.
//!
//! Without the feature `mod` there is only what the app needs: the setting for its page, and which
//! files belong to the mod.
#[cfg(feature = "mod")]
mod colors;
#[cfg(feature = "fixtures")]
pub use colors::{fixture, Look, PriestColors};

pub const ID: &str = "priest-colors";
pub const SETTINGS: &str = include_str!("../../../release/modules/priest-colors/config.json");
/// Off: Celestial Gold. On: Sakura Contrast.
pub const SAKURA: &str = "sakuraContrast";
/// The GPKs in a profile's `modules` folder that belong to this mod.
pub const PROFILE_PACKAGES: [&str; 3] = [
    "priest-colors/data/celestial-gold.gpk",
    "priest-colors/data/sakura.gpk",
    "priest-colors/data/S1UI_CardComposeWindow.gpk",
];

#[cfg(feature = "mod")]
toolbox_plugin::export!("priest-colors", toolbox_plugin_priest_colors, toolbox_plugin::launch::only);
#[cfg(feature = "mod")]
toolbox_plugin::export_launch!(toolbox_launch1_priest_colors, colors::PriestColors::load);
