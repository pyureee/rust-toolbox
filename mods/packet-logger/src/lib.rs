//! Packet Logger: everything that the game and the server send each other. The window is in the
//! app and reads it through `toolbox_plugin::inspector`.
//!
//! Without the feature `mod` there is only what that window uses.
#[cfg(feature = "mod")]
pub mod capture;
#[cfg(feature = "mod")]
pub mod format;
pub mod hex;
#[cfg(feature = "mod")]
mod install;
#[cfg(feature = "mod")]
pub mod registry;

pub use toolbox_plugin::inspector::View;

pub const ID: &str = "packet-logger";

pub fn local_time(timestamp: u64) -> String {
    i64::try_from(timestamp)
        .ok()
        .and_then(|seconds| chrono::DateTime::<chrono::Utc>::from_timestamp(seconds, 0))
        .map(|date| {
            date.with_timezone(&chrono::Local)
                .format("%H:%M:%S")
                .to_string()
        })
        .unwrap_or_else(|| timestamp.to_string())
}

#[cfg(feature = "mod")]
toolbox_plugin::export!("packet-logger", toolbox_plugin_packet_logger, install::install);
#[cfg(feature = "mod")]
toolbox_plugin::export_inspector!(toolbox_inspector1_packet_logger, install::open);
