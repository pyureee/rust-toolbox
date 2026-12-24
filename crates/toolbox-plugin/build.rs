//! Works out the name of this kit. The app and a mod hand each other Rust values, so both have to
//! be made from the same description of them, with the same compiler. The name is a fingerprint of
//! all that: the app only runs a mod that has the same one.
use sha2::{Digest, Sha256};
use std::{env, fs, path::Path, process::Command};

/// The files that describe what goes from one to the other.
const SHARED: [&str; 4] =
    ["src/api.rs", "Cargo.toml", "../toolbox-core/src/codec.rs", "../toolbox-core/src/hooks.rs"];
/// Other people's crates whose values go from one to the other.
const CRATES: [&str; 6] = ["anyhow", "equivalent", "foldhash", "hashbrown", "indexmap", "serde_json"];

fn main() {
    let here = env::var("CARGO_MANIFEST_DIR").unwrap();
    let here = Path::new(&here);
    let read = |file: &str| {
        let path = here.join(file);
        println!("cargo:rerun-if-changed={}", path.display());
        fs::read_to_string(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display())).replace("\r\n", "\n")
    };
    let mut name = Sha256::new();
    for file in SHARED {
        name.update(read(file));
    }
    let lock = read("../../Cargo.lock");
    for package in lock.split("[[package]]") {
        let line = |key: &str| package.lines().find(|line| line.starts_with(key)).unwrap_or_default();
        if CRATES.iter().any(|name| line("name = ") == format!("name = \"{name}\"")) {
            name.update(format!("{}{}{}", line("name = "), line("version = "), line("checksum = ")));
        }
    }
    let compiler = Command::new(env::var_os("RUSTC").unwrap()).arg("-vV").output().unwrap();
    name.update(compiler.stdout);
    name.update(env::var("TARGET").unwrap());
    let name: String = name.finalize()[..6].iter().map(|byte| format!("{byte:02x}")).collect();
    println!("cargo:rustc-env=TOOLBOX_KIT={name}");
}
