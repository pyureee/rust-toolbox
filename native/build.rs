//! Builds the small files of every mod (`release/modules`) into the program, so that a
//! mod can be added without downloading anything.
use std::{env, fs, path::{Path, PathBuf}};

fn files(folder: &Path, prefix: &str, found: &mut Vec<(String, PathBuf)>) {
    for entry in fs::read_dir(folder).unwrap() {
        let entry = entry.unwrap();
        let name = format!("{prefix}{}", entry.file_name().to_str().unwrap());
        if entry.file_type().unwrap().is_dir() {
            files(&entry.path(), &format!("{name}/"), found);
        } else {
            found.push((name, entry.path()));
        }
    }
}

fn main() {
    let modules = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").unwrap()).join("../release/modules");
    println!("cargo:rerun-if-changed={}", modules.display());
    let mut found = Vec::new();
    files(&modules, "", &mut found);
    found.sort();
    let mut source = String::from("pub static FILES: &[(&str, &[u8])] = &[\n");
    for (name, path) in found {
        source += &format!("({name:?}, include_bytes!({:?})),\n", path.canonicalize().unwrap());
    }
    source += "];\n";
    fs::write(PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("mod_files.rs"), source).unwrap();
}
