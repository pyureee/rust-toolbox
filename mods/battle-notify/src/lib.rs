//! Messages on your screen in fights. The settings page in the app uses all but the engine.
pub mod config;
#[cfg(feature = "mod")]
mod engine;
pub mod events;
pub mod notify;
pub mod state;

#[cfg(feature = "mod")]
toolbox_plugin::export!("battle-notify", toolbox_plugin_battle_notify, engine::install);
