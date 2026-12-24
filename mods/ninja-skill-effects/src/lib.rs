//! Ninja Skill Effects: colors for the Ninja's skill effects.
//!
//! Without the feature `mod` there is only what the app needs: which files belong to the mod, for
//! importing it and for checking a profile.
#[cfg(feature = "mod")]
mod effects;

pub const ID: &str = "ninja-skill-effects";
/// The JavaScript mod this port replaces; its folder name is accepted by "Install mod folder".
pub const SOURCE_ID: &str = "cute-ninja";
/// The GPKs a native profile may hold, relative to the profile's `modules` folder: the base package
/// the colors are built from, the package built from `config.json`, and the session map anchor.
pub const PROFILE_PACKAGES: [&str; 3] = [
    "ninja-skill-effects/data/NinjaSkillColors.gpk",
    "ninja-skill-effects/data/selected.gpk",
    "ninja-skill-effects/data/S1UI_CardComposeWindow.gpk",
];

#[cfg(feature = "mod")]
toolbox_plugin::export!("ninja-skill-effects", toolbox_plugin_ninja_skill_effects, toolbox_plugin::launch::only);
#[cfg(feature = "mod")]
toolbox_plugin::export_launch!(toolbox_launch1_ninja_skill_effects, effects::NinjaEffects::load);
