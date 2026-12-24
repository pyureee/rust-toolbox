//! FPS Utils native filters, commands, settings migrations and game menus.
#[cfg(feature = "mod")]
mod commands;
#[cfg(feature = "mod")]
mod engine;
pub mod menu;
#[cfg(feature = "mod")]
mod packets;
pub mod settings;
pub mod ui;
mod ui_generated;
pub use ui_generated::render;

pub const ID: &str = "fps-utils";

#[cfg(feature = "mod")]
toolbox_plugin::export!("fps-utils", toolbox_plugin_fps_utils, engine::install);
