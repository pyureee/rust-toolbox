//! Native port of Volframid/lotus-cycle 1.0.8 (`index.js`, `lib/cycle.js`,
//! `lib/followup.js`, `lib/json-store.js`, `lib/command-owner.js`).
//! The pinned JavaScript lives in `docs/lotus-cycle-reference-1.0.8` as a
//! development reference only; it is never executed by the toolbox.
//!
//! Re-entrancy: every send sets `sending` first. All hooks and listeners of this
//! module check it before taking the state lock (the original skipped its own
//! sends with the same flag, or with `fake: false` filters), so the lock is never
//! taken twice on one stack.

// The app only uses `validate_config_value`.
#[cfg_attr(not(feature = "mod"), allow(dead_code))]
mod config;
#[cfg(feature = "mod")]
mod engine;

pub use config::validate_config_value;

pub const ID: &str = "lotus-cycle";

#[cfg(feature = "mod")]
toolbox_plugin::export!("lotus-cycle", toolbox_plugin_lotus_cycle, engine::install);
