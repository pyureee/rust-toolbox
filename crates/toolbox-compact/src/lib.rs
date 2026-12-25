//! Shared compact datacenter storage and copy-on-write JSON snapshots.
pub mod compact_attributes;
#[cfg(feature = "memory-profile")]
pub mod metrics;
pub mod snapshot_value;
