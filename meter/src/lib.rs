//! Native Shinra combat model. No CLR, WPF, packet sniffer or updater is started.
//! Source contracts: reference/asura, pinned by reference/installed-assemblies.json.
pub mod abnormality;
pub mod aggregate;
mod archive;
pub mod catalog;
pub mod chat;
pub mod combat;
pub mod copy;
pub mod document;
mod effect_types;
pub mod entity;
pub mod events;
pub mod export;
pub mod files;
pub mod geometry;
pub mod graph;
pub mod hotkeys;
pub mod hud;
pub mod intervals;
pub mod preferences;
pub mod presence;
pub mod presentation;
pub mod protocol;
pub mod replay;
pub mod report;
mod same_buff;
pub mod settings;
pub mod table;

pub const TICKS_PER_SECOND: i64 = 10_000_000;
pub const TICKS_PER_MILLISECOND: i64 = 10_000;
pub const UNIX_EPOCH_TICKS: i64 = 621_355_968_000_000_000;
