//! Native Ping Remover classes, emulation, helpers and bundled plugins.
//! Source-fixture qualification is distinct from live gameplay acceptance.
pub mod abnormality;
pub mod app;
pub mod auto_block;
mod berserker_charge;
pub mod boomerang;
#[cfg(test)]
mod burn_replay;
pub mod command;
pub mod data;
pub mod defs;
pub mod effects;
pub mod emulation;
pub mod entry;
pub mod flatten;
pub mod hardcoded;
pub mod history;
pub mod host;
pub mod kernel;
pub mod keyboard;
pub mod lancer_entry;
pub mod lancer_hits;
mod lancer_onslaught;
pub mod lancer_prediction;
pub mod log;
pub mod movement;
pub mod ninja_live;
pub mod ninja_qa;
pub mod ninja_retry;
pub mod ninja_transitions;
pub mod plugins;
pub mod settings;
pub mod skills;
mod sorcerer_arcane_pulse;
pub mod state;
#[cfg(test)]
mod test_support;
#[cfg(test)]
mod cast_benchmark;
pub mod timers;
