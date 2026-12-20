use anyhow::{Context, Result};
use std::{
    io::{BufRead, Write},
    path::Path,
};
use toolbox_meter::{
    aggregate::Selection,
    combat::Meter,
    replay::{self, Event},
    settings::Settings,
};
fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("upgrade-settings") if args.len() == 4 => {
            let destination = Path::new(&args[3]);
            anyhow::ensure!(!destination.exists(), "Upgrade destination already exists");
            let mut original = Settings::import_window_xml(&std::fs::read_to_string(&args[1])?)?;
            let path = Path::new(&args[1]).with_file_name("hotkeys.xml");
            if path.exists() {
                original.hotkeys =
                    toolbox_meter::hotkeys::Hotkeys::import_xml(&std::fs::read_to_string(path)?)?;
            }
            let settings = Settings::upgrade_missing_sections(
                serde_json::from_slice(&std::fs::read(&args[2])?)?,
                &original,
            )?;
            let mut file = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(destination)?;
            serde_json::to_writer_pretty(&mut file, &settings)?;
            file.write_all(b"\n")?;
            println!("Preserved native settings and imported missing original settings sections.");
        }
        Some("import-window") if args.len() == 3 => {
            let path = Path::new(&args[2]);
            anyhow::ensure!(
                !path.exists(),
                "Output already exists; existing settings were not replaced"
            );
            let mut settings = Settings::import_window_xml(&std::fs::read_to_string(&args[1])?)?;
            let hotkeys = Path::new(&args[1]).with_file_name("hotkeys.xml");
            if hotkeys.exists() {
                let remove = settings.hotkeys.remove_alt_enter;
                settings.hotkeys = toolbox_meter::hotkeys::Hotkeys::import_xml(
                    &std::fs::read_to_string(hotkeys)?,
                )?;
                settings.hotkeys.remove_alt_enter = remove;
            }
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            let mut file = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(path)?;
            serde_json::to_writer_pretty(&mut file, &settings)?;
            file.write_all(b"\n")?;
            println!("Imported meter preferences; software auto-update was not imported.");
        }
        Some("replay") if args.len() == 2 => {
            let file = std::io::BufReader::new(std::fs::File::open(&args[1])?);
            let mut meter = Meter::default();
            let mut rejected = std::collections::BTreeMap::<String, u64>::new();
            for (index, line) in file.lines().enumerate() {
                let line = line?;
                if line.trim().is_empty() {
                    continue;
                }
                let event: Event = serde_json::from_str(&line)
                    .with_context(|| format!("Invalid replay event at line {}", index + 1))?;
                if let Err(reason) = replay::apply(&mut meter, event) {
                    *rejected.entry(format!("{reason:?}")).or_default() += 1;
                }
            }
            serde_json::to_writer_pretty(
                std::io::stdout(),
                &serde_json::json!({"summary":meter.summary(Selection::All),"rejected":rejected,"event_storage_bytes":meter.hits.capacity()*std::mem::size_of::<toolbox_meter::combat::Hit>(),"game_or_capture_started":false}),
            )?;
            println!();
        }
        _ => anyhow::bail!(
            "Use meter-tool import-window <window.xml> <new config.json> | replay <events.jsonl>"
        ),
    }
    Ok(())
}
