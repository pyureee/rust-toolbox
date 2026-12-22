//! Every packet TCC reads, built from its real layout, must be accepted without a panic, and TCC
//! may only ask for fields the layout has. The layouts are not part of this crate: point
//! `TCC_LAYOUTS` at a folder of `NAME.version.def` files, or the check covers TCC's own ones only.
use std::collections::BTreeMap;
use toolbox_tcc::{testing, Event};

fn layouts() -> BTreeMap<&'static str, String> {
    let mut found: BTreeMap<&'static str, (u32, String)> = BTreeMap::new();
    let wanted = toolbox_tcc::packets();
    if let Some(folder) = std::env::var_os("TCC_LAYOUTS") {
        for entry in std::fs::read_dir(folder).unwrap().flatten() {
            let file = entry.file_name().to_string_lossy().into_owned();
            let mut parts = file.split('.');
            let (Some(name), Some(version)) = (parts.next(), parts.next().and_then(|v| v.parse::<u32>().ok())) else { continue };
            let Some(name) = wanted.get(name) else { continue };
            if found.get(name).is_none_or(|(old, _)| version > *old) { found.insert(name, (version, std::fs::read_to_string(entry.path()).unwrap())); }
        }
    }
    let mut all: BTreeMap<_, _> = found.into_iter().map(|(name, (_, text))| (name, text)).collect();
    for (name, text) in toolbox_tcc::layouts() { all.entry(name).or_insert_with(|| text.to_owned()); }
    all
}
#[test]
fn every_packet_is_read_with_the_field_names_it_really_has() {
    let layouts = layouts();
    if std::env::var_os("TCC_LAYOUTS").is_some() {
        let unknown: Vec<_> = toolbox_tcc::packets().into_iter().filter(|name| !layouts.contains_key(name)).collect();
        assert!(unknown.is_empty(), "no layout for {unknown:?}");
    }
    let mut problems = vec![];
    for number in [0, 1, 2, 3] {
        let mut t = testing::tcc();
        // Twice: the second time a character is logged in and lists are filled.
        for round in 0..2 {
            for (name, layout) in &layouts {
                let packet = testing::from_layout(name, layout, number).unwrap_or_else(|error| panic!("{name}: {error:#}"));
                testing::missing();
                t.packet(&packet);
                t.tick(1_700_000_000_000 + round * 1000);
                t.take_actions();
                problems.extend(testing::missing().into_iter().map(|field| format!("reading {name}: {field}")));
            }
        }
        t.event(Event::Settings);
    }
    problems.sort();
    problems.dedup();
    assert!(problems.is_empty(), "fields that do not exist:\n{}", problems.join("\n"));
}
