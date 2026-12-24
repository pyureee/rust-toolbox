//! Puts two manifests into the DLL: `windows.manifest` is for `src/apart.rs`. With `controls.manifest`
//! Windows gives it the newer controls that GPUI needs, whichever program loads it.
use std::{env, fs, path::PathBuf};
fn main() {
    println!("cargo:rerun-if-changed=windows.manifest");
    println!("cargo:rerun-if-changed=controls.manifest");
    if env::var_os("CARGO_FEATURE_MOD").is_none() || env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    // Two versions of TCC can be loaded one after the other, and each needs names of its own.
    let text = fs::read_to_string("windows.manifest").unwrap().replace("VERSION", &format!("{}.0", env::var("CARGO_PKG_VERSION").unwrap()));
    let controls = fs::read("controls.manifest").unwrap();
    // A compiled resource: an empty one first, then each manifest (type 24) with its number.
    // Windows itself looks for number 2 while it loads a DLL.
    let head = |length: usize, kind: u16, number: u16| {
        let mut head = [length as u32, 32].map(u32::to_le_bytes).concat();
        head.extend([0xffff, kind, 0xffff, number].map(u16::to_le_bytes).concat());
        head.extend([0; 16]);
        head
    };
    let mut resource = head(0, 0, 0);
    for (number, manifest) in [(2, controls), (100, text.into_bytes())] {
        resource.extend(head(manifest.len(), 24, number));
        resource.extend(manifest);
        resource.resize(resource.len().next_multiple_of(4), 0);
    }
    let file = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("windows.res");
    fs::write(&file, resource).unwrap();
    println!("cargo:rustc-link-arg={}", file.display());
}
