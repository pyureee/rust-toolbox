use std::{env, fs, path::PathBuf};
fn main() {
    embed_windows_icon();
    if env::var_os("CARGO_FEATURE_SHINRA_PREVIEW").is_none() {
        return;
    }
    let directory =
        PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").unwrap()).join("../../meter/assets/ui");
    println!("cargo:rerun-if-changed={}", directory.display());
    let mut files: Vec<_> = fs::read_dir(&directory)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|extension| extension == "svg"))
        .collect();
    files.sort();
    let mut source = String::new();
    let mut entries = String::from("pub static ICONS: &[(&str, &[u8])] = &[\n");
    for (idx, path) in files.iter().enumerate() {
        let const_name = format!("ICON_RAW_{idx}");
        source.push_str(&format!(
            "const {const_name}: &[u8] = include_bytes!({:?});\n",
            path
        ));
        // GPUI scales SVGs by width. Give settings glyphs a square canvas
        // to reproduce WPF's uniform fit, including tall and narrow paths.
        let svg = fs::read_to_string(path).unwrap();
        if let Some((_, rest)) = svg.split_once("viewBox=\"") {
            if let Some((bounds, _)) = rest.split_once('"') {
                let numbers: Vec<f64> = bounds
                    .split_whitespace()
                    .filter_map(|n| n.parse().ok())
                    .collect();
                if let [x, y, w, h] = numbers.as_slice() {
                    let filename = format!("settings-{}", path.file_name().unwrap().to_string_lossy());
                    if (w - h).abs() < 1e-6 {
                        // Already square: alias the original bytes with zero binary duplication.
                        entries.push_str(&format!("({filename:?}, {const_name}),\n"));
                    } else {
                        let side = w.max(*h);
                        let square = format!(
                            "viewBox=\"{} {} {side} {side}\"",
                            x - (side - w) / 2.,
                            y - (side - h) / 2.
                        );
                        let generated =
                            PathBuf::from(env::var_os("OUT_DIR").unwrap()).join(&filename);
                        fs::write(
                            &generated,
                            svg.replacen(&format!("viewBox=\"{bounds}\""), &square, 1),
                        )
                        .unwrap();
                        entries.push_str(&format!("({filename:?}, include_bytes!({generated:?})),\n"));
                    }
                }
            }
        }
        entries.push_str(&format!(
            "({:?}, {const_name}),\n",
            path.file_name().unwrap().to_str().unwrap(),
        ));
    }
    entries.push_str("];\n");
    source.push_str(&entries);
    fs::write(
        PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("shinra_icons.rs"),
        source,
    )
    .unwrap();
}
fn embed_windows_icon() {
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let root = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").unwrap());
    let icon = root.join("assets/toolbox.ico");
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let script = out.join("toolbox.rc");
    let resource = out.join("toolbox.res");
    println!("cargo:rerun-if-changed={}", icon.display());
    for name in ["RC", "GPUI_FXC_PATH", "WindowsSdkVerBinPath"] {
        println!("cargo:rerun-if-env-changed={name}");
    }
    // Keep the application icon inside the PE resources; no runtime .ico file
    // or additional resource-building crate is needed by the portable release.
    fs::write(
        &script,
        format!(
            "101 ICON \"{}\"\n",
            icon.to_string_lossy().replace('\\', "/")
        ),
    )
    .unwrap();
    let compiler = env::var_os("RC")
        .map(PathBuf::from)
        .or_else(|| {
            env::var_os("GPUI_FXC_PATH").and_then(|path| {
                let path = PathBuf::from(path).parent()?.join("rc.exe");
                path.is_file().then_some(path)
            })
        })
        .or_else(|| {
            env::var_os("WindowsSdkVerBinPath").and_then(|path| {
                let path = PathBuf::from(path).join("x64/rc.exe");
                path.is_file().then_some(path)
            })
        })
        .or_else(|| {
            let kits = PathBuf::from(env::var_os("ProgramFiles(x86)")?).join("Windows Kits/10/bin");
            let mut versions: Vec<_> = fs::read_dir(kits)
                .ok()?
                .filter_map(Result::ok)
                .map(|entry| entry.path().join("x64/rc.exe"))
                .filter(|path| path.is_file())
                .collect();
            versions.sort();
            versions.pop()
        })
        .unwrap_or_else(|| PathBuf::from("rc.exe"));
    let result = std::process::Command::new(&compiler)
        .arg("/nologo")
        .arg("/fo")
        .arg(&resource)
        .arg(&script)
        .output()
        .unwrap_or_else(|error| {
            panic!(
                "Windows SDK resource compiler {}: {error}",
                compiler.display()
            )
        });
    assert!(
        result.status.success(),
        "Compiling Toolbox icon: {} {}",
        String::from_utf8_lossy(&result.stdout),
        String::from_utf8_lossy(&result.stderr)
    );
    for bin in ["toolbox-native-gui", "rust-toolbox-launcher"] {
        println!("cargo:rustc-link-arg-bin={bin}={}", resource.display());
    }
    if std::env::var_os("CARGO_FEATURE_MEMORY_PROFILE").is_some() {
        println!("cargo:rustc-link-arg-bin=toolbox-memory-candidate={}",resource.display());
    }
}
