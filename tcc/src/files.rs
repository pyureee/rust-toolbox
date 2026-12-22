//! Saving without ever leaving a half-written file.
use anyhow::{Context, Result};
use std::path::Path;
pub fn write(path: &Path, bytes: &[u8]) -> Result<()> {
    if std::fs::read(path).is_ok_and(|old| old == bytes) { return Ok(()); }
    if let Some(folder) = path.parent() { std::fs::create_dir_all(folder)?; }
    let temporary = path.with_extension("tmp");
    std::fs::write(&temporary, bytes).with_context(|| format!("Writing {}", temporary.display()))?;
    std::fs::rename(&temporary, path).with_context(|| format!("Saving {}", path.display()))
}
