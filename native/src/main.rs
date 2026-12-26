use anyhow::{bail, Context, Result};
use serde_json::{json, Value};
use std::{
    io::{self, BufRead, Write},
    path::PathBuf,
};
use toolbox_native::{engine::Engine, profile::init_demo};

fn output(value: Value) -> Result<()> {
    let stdout = io::stdout();
    let mut out = stdout.lock();
    serde_json::to_writer(&mut out, &value)?;
    writeln!(out)?;
    out.flush()?;
    Ok(())
}

fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    if args.is_empty() || args == ["--help"] {
        println!("Native Rust Toolbox test build\n  toolbox-native init-demo --profile <new directory>\n  toolbox-native serve --profile <native directory>\n  toolbox-native inspect --profile <native directory>\n  toolbox-native install-mod --profile <native directory> --from <mod folder>\n  toolbox-native import-profile --from <Toolbox directory> --profile <new directory> --protocol <version> --major <patch> [--minor <patch>]\n  toolbox-native update-keygen <new private key file>\n  toolbox-native update-package --from <release folder> --out <new folder>\n  toolbox-native update-sign --archive <update zip> --version <x.y.z> --key <private key file> --out <folder>\n  toolbox-native mod-packs --from <install folder> --out <new folder>\n  toolbox-native mod-packs --check <folder>\n  toolbox-native mod-list --from <folder> --key <private key file> --out <folder> [--published <mods.json>]\n  toolbox-native mod-list --published-check\n  toolbox-native starter-profile <install folder>\n\nOrdinary imports and demos stay offline. A checksum-pinned game-client manifest enables the native game bridge.\nserve accepts one JSON control per stdin line: status, settings, set, camera, stop. EOF stops all workers.");
        return Ok(());
    }
    if args[0] == "import-profile" {
        let mut source = None;
        let mut destination = None;
        let mut protocol = None;
        let mut major = None;
        let mut minor = 0;
        let mut index = 1;
        while index < args.len() {
            let value = args
                .get(index + 1)
                .context("Import option requires a value")?;
            match args[index].as_str() {
                "--from" => source = Some(PathBuf::from(value)),
                "--profile" => destination = Some(PathBuf::from(value)),
                "--protocol" => protocol = Some(value.parse()?),
                "--major" => major = Some(value.parse()?),
                "--minor" => minor = value.parse()?,
                _ => bail!("Unknown import option"),
            };
            index += 2;
        }
        let report = toolbox_native::import::import_profile(
            &source.context("Specify --from")?,
            &destination.context("Specify --profile")?,
            protocol.context("Specify --protocol")?,
            major.context("Specify --major")?,
            minor,
        )?;
        return output(
            json!({"imported":report.modules.len(),"enabled":report.modules.iter().filter(|module|module.enabled).count(),"excluded":report.excluded,"protocol_builtins":report.protocol_builtins,"status":"Unported enabled modules remain startup blockers; see import-report.json and profile.json"}),
        );
    }
    if args[0] == "update-keygen" {
        // The release signing key. Never overwrites an existing key file.
        anyhow::ensure!(args.len() == 2, "Use update-keygen <new private key file>");
        let path = PathBuf::from(&args[1]);
        let (private, public) = toolbox_native::updates::generate_key()?;
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .with_context(|| format!("Couldn't create {} (key files are never overwritten)", path.display()))?;
        file.write_all(private.as_bytes())?;
        return output(json!({
            "private_key_file": path,
            "public_key": public,
            "next": "Put public_key in UPDATE_PUBLIC_KEY (native/src/updates.rs). Keep the private key file secret and backed up: copies with this public key only install updates signed by it."
        }));
    }
    if args[0] == "update-package" {
        // Only packs, so it needs no key. The list that copies check is made by update-sign.
        let ["--from", from, "--out", out] = args[1..].iter().map(String::as_str).collect::<Vec<_>>()[..] else {
            bail!("Use update-package --from <folder laid out like the install> --out <new folder>")
        };
        let archive = toolbox_native::updates::make_archive(&PathBuf::from(from), &PathBuf::from(out))?;
        return output(json!({"archive": archive}));
    }
    if args[0] == "update-sign" {
        let ["--archive", archive, "--version", version, "--key", key, "--out", out] =
            args[1..].iter().map(String::as_str).collect::<Vec<_>>()[..]
        else {
            bail!("Use update-sign --archive <update zip> --version <x.y.z> --key <private key file> --out <folder>")
        };
        let private = std::fs::read_to_string(key).context("Reading the private key")?;
        let public = toolbox_native::updates::public_key_of(&private)?;
        let expected = toolbox_native::updates::UPDATE_PUBLIC_KEY.trim();
        anyhow::ensure!(
            !expected.is_empty(),
            "This build has no UPDATE_PUBLIC_KEY, so no copy could install the package"
        );
        anyhow::ensure!(
            public == expected,
            "This private key doesn't match UPDATE_PUBLIC_KEY in this build; copies would refuse the package"
        );
        let summary =
            toolbox_native::updates::sign_archive(&PathBuf::from(archive), version, &private, &PathBuf::from(out))?;
        return output(json!({
            "version": summary.version,
            "files": summary.files,
            "archive_bytes": summary.archive_bytes,
            "attach_to_release": [
                toolbox_native::updates::PACKAGE_ARCHIVE,
                toolbox_native::updates::PACKAGE_MANIFEST,
                toolbox_native::updates::PACKAGE_SIGNATURE
            ]
        }));
    }
    if args[0] == "mod-packs" {
        // mod-packs --from <install folder> --out <new folder>, or --check <folder with the packs>
        return match args[1..].iter().map(String::as_str).collect::<Vec<_>>()[..] {
            ["--from", from, "--out", out] => {
                let packs = toolbox_native::mod_store::make_packs(&PathBuf::from(from), &PathBuf::from(out))?;
                output(json!(packs.iter().map(|pack| json!({"archive": pack.archive, "bytes": pack.size})).collect::<Vec<_>>()))
            }
            ["--check", folder] => output(json!(toolbox_native::updates::packs::check(&PathBuf::from(folder))?)),
            _ => bail!("Use mod-packs --from <install folder> --out <new folder>, or mod-packs --check <folder>"),
        };
    }
    if args[0] == "mod-list" {
        // mod-list --from <folder with <mod>.dll> --key <private key file> --out <folder> [--published <mods.json>]
        // mod-list --published-check
        return match args[1..].iter().map(String::as_str).collect::<Vec<_>>()[..] {
            ["--from", from, "--key", key, "--out", out, ref rest @ ..] => {
                let (published, prune_old_kits) = match rest {
                    [] => (None, false),
                    ["--prune-old-kits"] => (None, true),
                    ["--published", list] => (Some(PathBuf::from(list)), false),
                    ["--published", list, "--prune-old-kits"]
                    | ["--prune-old-kits", "--published", list] => {
                        (Some(PathBuf::from(list)), true)
                    }
                    _ => bail!("Use --published <mods.json> [--prune-old-kits]"),
                };
                let key = std::fs::read_to_string(key)?;
                output(json!(toolbox_native::updates::plugins::make(
                    &PathBuf::from(from),
                    published.as_deref(),
                    &key,
                    &PathBuf::from(out),
                    prune_old_kits,
                )?))
            }
            ["--published-check"] => output(json!(toolbox_native::updates::plugins::all_published(env!("CARGO_PKG_VERSION"))?)),
            _ => bail!("Use mod-list --from <folder> --key <file> --out <folder> [--published <mods.json>], or mod-list --published-check"),
        };
    }
    if args[0] == "starter-profile" {
        // starter-profile <install folder>: the mods a new install starts with, and their files.
        anyhow::ensure!(args.len() == 2, "Use starter-profile <install folder>");
        let profile = toolbox_native::mod_store::make_starter(&PathBuf::from(&args[1]))?;
        return output(json!(profile.modules.iter().map(|module| &module.id).collect::<Vec<_>>()));
    }
    if args[0] == "install-mod" {
        // The GUI's "Install mod folder", for a mod with a compiled native port.
        anyhow::ensure!(
            args.len() == 5 && args[1] == "--profile" && args[3] == "--from",
            "Use install-mod --profile <native directory> --from <mod folder>"
        );
        let (id, detail) = toolbox_native::import::install_local_native(
            &PathBuf::from(&args[2]),
            &PathBuf::from(&args[4]),
        )?;
        return output(json!({"installed":id,"name":detail.name,"version":detail.version}));
    }
    if args.len() != 3 || args[1] != "--profile" {
        bail!("Use init-demo|serve --profile <directory>");
    }
    let root = PathBuf::from(&args[2]);
    match args[0].as_str() {
        "init-demo" => {
            init_demo(&root)?;
            output(json!({"created": root, "scope":"synthetic native fixture"}))?;
        }
        "serve" => {
            let mut engine = Engine::start(&root)?;
            output(json!({"event":"ready", "pid":std::process::id(),"state":engine.snapshot()}))?;
            for line in io::stdin().lock().lines() {
                let line = line.context("Reading native control")?;
                if line.trim().is_empty() {
                    continue;
                }
                let result = serde_json::from_str::<Value>(&line).context("Expected JSON control");
                if result
                    .as_ref()
                    .is_ok_and(|value| value["command"] == "stop")
                {
                    break;
                }
                match result.and_then(|message| engine.control(message)) {
                    Ok(value) => output(json!({"ok":true,"result":value}))?,
                    Err(error) => output(json!({"ok":false,"error":format!("{error:#}")}))?,
                }
            }
            engine.stop();
            output(json!({"event":"stopped", "state":engine.snapshot()}))?;
        }
        "inspect" => {
            let profile = toolbox_native::profile::Profile::load(&root)?;
            let bridge = toolbox_native::bridge::Config::load(&root);
            let native_game_bridge = bridge.as_ref().is_ok_and(|bridge| bridge.is_some());
            let readiness = profile.ensure_startable().and_then(|_| bridge.map(|_| ()));
            let incomplete = toolbox_native::mod_store::incomplete(&root, &profile);
            output(
                json!({"profile":profile,"native_game_bridge":native_game_bridge,"ready_to_start":readiness.is_ok(),"startup_blocker":readiness.err().map(|error|format!("{error:#}")),"incomplete":incomplete}),
            )?;
        }
        _ => bail!("Unknown native command"),
    }
    Ok(())
}
