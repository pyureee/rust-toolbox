//! Environment-driven paths for tests that read external reference data.
//! None of these helpers fall back to hardcoded personal or machine-local paths;
//! when a variable is unset or missing, they print a skip notice and return `None`.
use std::path::{Path, PathBuf};

fn env_dir(var: &str) -> Option<PathBuf> {
    let Some(value) = std::env::var_os(var) else {
        eprintln!("needs reference data ({var}); skipped");
        return None;
    };
    let path = PathBuf::from(value);
    if !path.is_dir() {
        eprintln!("needs reference data ({var} -> {}); skipped", path.display());
        return None;
    }
    Some(path)
}

fn env_child(var: &str, rel: &str) -> Option<PathBuf> {
    let base = env_dir(var)?;
    let path = base.join(rel);
    if !path.exists() {
        eprintln!(
            "needs reference data ({var}/{rel}); skipped"
        );
        return None;
    }
    Some(path)
}

fn read_json_at(path: &Path, label: &str) -> Option<serde_json::Value> {
    let raw = std::fs::read_to_string(path)
        .unwrap_or_else(|error| panic!("reading {label} ({}): {error}", path.display()));
    Some(
        serde_json::from_str(&raw)
            .unwrap_or_else(|error| panic!("parsing {label} ({}): {error}", path.display())),
    )
}

pub fn reference_dir() -> Option<PathBuf> {
    env_dir("RUST_TOOLBOX_REFERENCE")
}

pub fn reference_path(rel: &str) -> Option<PathBuf> {
    env_child("RUST_TOOLBOX_REFERENCE", rel)
}

pub fn release_dir() -> Option<PathBuf> {
    env_dir("RUST_TOOLBOX_RELEASE")
}

pub fn release_path(rel: &str) -> Option<PathBuf> {
    env_child("RUST_TOOLBOX_RELEASE", rel)
}

pub fn docs_dir() -> Option<PathBuf> {
    env_dir("RUST_TOOLBOX_DOCS")
}

pub fn docs_path(rel: &str) -> Option<PathBuf> {
    env_child("RUST_TOOLBOX_DOCS", rel)
}

pub fn docs_json(rel: &str) -> Option<serde_json::Value> {
    let path = docs_path(rel)?;
    read_json_at(&path, rel)
}

pub fn meter_reference_path(rel: &str) -> Option<PathBuf> {
    env_child("RUST_TOOLBOX_METER_REFERENCE", rel)
}

pub fn meter_reference_json(rel: &str) -> Option<serde_json::Value> {
    let path = meter_reference_path(rel)?;
    read_json_at(&path, rel)
}

pub fn meter_parity_stage() -> Option<PathBuf> {
    env_dir("RUST_TOOLBOX_METER_PARITY_STAGE")
}

pub fn game_cooked_pc() -> Option<PathBuf> {
    env_dir("RUST_TOOLBOX_GAME_COOKED_PC")
}

pub fn skill_snapshot_dir() -> Option<PathBuf> {
    env_dir("RUST_TOOLBOX_SKILL_SNAPSHOT")
}
