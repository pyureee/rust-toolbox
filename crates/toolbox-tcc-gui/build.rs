//! Puts every picture, icon and font of `assets` into the program.
use std::{env, fs, path::{Path, PathBuf}};
fn main() {
    let root = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").unwrap()).join("assets");
    println!("cargo:rerun-if-changed={}", root.display());
    let mut files = vec![];
    visit(&root, &mut files);
    files.sort();
    let mut source = String::from("pub static FILES: &[(&str, &[u8])] = &[\n");
    for file in files {
        if file.extension().is_some_and(|e| e == "md" || e == "txt") { continue; }
        let name = file.strip_prefix(&root).unwrap().to_string_lossy().replace('\\', "/").to_lowercase();
        source.push_str(&format!("({name:?}, include_bytes!({file:?})),\n"));
    }
    source.push_str("];\n");
    fs::write(PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("assets.rs"), source).unwrap();
}
fn visit(folder: &Path, files: &mut Vec<PathBuf>) {
    println!("cargo:rerun-if-changed={}", folder.display());
    for entry in fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() { visit(&path, files); } else { files.push(path); }
    }
}
