//! Achievement Tracker, by Memenymous: one message for every step of an achievement.
//!
//! The names and goals come from the game itself. Everything here runs between
//! packets, so a slow answer never holds up the game.
use serde_json::{json, Value};

#[cfg(feature = "mod")]
mod engine;

pub const ID: &str = "achievement-tracker";
pub const NAME: &str = "Achievement Tracker";
/// Where a message appears.
pub const SCREEN: &str = "screen";
pub const CHAT: &str = "chat";

pub fn defaults() -> Value {
    json!({"enabled":true,"screen":true,"chat":true})
}
/// The settings file for a folder without one. The original has no settings.
pub fn settings_file() -> Value {
    json!({"version":1,"data":defaults()})
}

#[cfg(feature = "mod")]
toolbox_plugin::export!("achievement-tracker", toolbox_plugin_achievement_tracker, engine::install);
