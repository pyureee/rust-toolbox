//! Checks what comes out of a preset file. It may come from someone else, so only known fields with
//! sensible values are taken.
use serde_json::{json, Map, Value};

pub(super) const FORMAT: &str = "preset-switch";
pub(super) const VERSION: i64 = 1;
pub(super) const MAX_FILE: u64 = 8 * 1024 * 1024;
pub const PARTS: [&str; 7] = ["equip", "costume", "servant", "cards", "talents", "crests", "polish"];
const NAME_MAX: usize = 24;
const LARGE: i64 = 1 << 31;

/// A whole number within the limits.
pub(super) fn whole(value: &Value, low: i64, high: i64) -> Option<i64> {
    let number = value.as_f64().filter(|number| number.fract() == 0.)?;
    (low as f64..=high as f64).contains(&number).then_some(number as i64)
}
fn digits(text: &str, most: usize) -> bool {
    (1..=most).contains(&text.len()) && text.bytes().all(|byte| byte.is_ascii_digit())
}
fn short(value: &Value, most: usize) -> Option<String> {
    Some(value.as_str()?.chars().take(most).collect())
}
/// An item's own number, saved as text because JavaScript can't hold it.
fn dbid(value: &Value) -> Option<String> {
    let text = value.as_str().map(str::to_owned).or_else(|| value.as_u64().map(|id| id.to_string()))?;
    digits(&text, 20).then_some(text)
}
pub(super) fn is_color(text: &str) -> bool {
    text.is_empty() || text.len() == 7 && text.starts_with('#') && text[1..].bytes().all(|byte| byte.is_ascii_hexdigit())
}
pub(super) fn is_icon(text: &str) -> bool {
    (1..=24).contains(&text.len())
        && text.bytes().all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
}

fn items(value: &Value) -> Option<Value> {
    let mut clean = Map::new();
    for (slot, item) in value.as_object()? {
        let Some(dbid) = dbid(&item["dbid"]).filter(|_| digits(slot, 2)) else { continue };
        let crystals: Vec<_> = item["crystals"].as_array().into_iter().flatten()
            .filter_map(|id| whole(id, 1, LARGE)).take(8).collect();
        clean.insert(slot.clone(), json!({
            "id": whole(&item["id"], 0, LARGE).unwrap_or(0),
            "dbid": dbid,
            "passivitySet": whole(&item["passivitySet"], 0, LARGE).unwrap_or(0),
            "crystals": crystals,
            "name": short(&item["name"], 120),
        }));
    }
    Some(clean.into())
}
/// What a preset holds for one character.
pub(super) fn snapshot(value: &Value) -> Map<String, Value> {
    let mut clean = Map::new();
    if value["savedAt"].is_number() {
        clean.insert("savedAt".into(), value["savedAt"].clone());
    }
    if let Some(crests) = value["crests"].as_array() {
        let crests: Vec<_> = crests.iter().filter_map(|id| whole(id, 1, LARGE)).take(300).collect();
        clean.insert("crests".into(), json!(crests));
    }
    if let Some(page) = whole(&value["epPreset"], 0, 15) {
        clean.insert("epPreset".into(), json!(page));
    }
    if let Some(polish) = value["polish"].as_object() {
        let polish: Map<_, _> = polish.iter()
            .filter(|(group, _)| digits(group, 9))
            .filter_map(|(group, id)| Some((group.clone(), json!(whole(id, 1, LARGE)?))))
            .collect();
        clean.insert("polish".into(), polish.into());
    }
    for key in ["equip", "costume"] {
        if let Some(items) = items(&value[key]) {
            clean.insert(key.into(), items);
        }
    }
    if let Some(servants) = value["servants"].as_array() {
        let servants: Vec<_> = servants.iter()
            .filter_map(|servant| Some(json!({
                "id": whole(&servant["id"], 0, LARGE)?,
                "dbid": dbid(&servant["dbid"])?,
                "type": whole(&servant["type"], 0, 20).unwrap_or(0),
                "name": short(&servant["name"], 60).unwrap_or_default(),
            })))
            .take(5)
            .collect();
        clean.insert("servants".into(), servants.into());
    }
    if let Some(preset) = whole(&value["cardPreset"], 0, 30) {
        clean.insert("cardPreset".into(), json!(preset));
    }
    clean
}
/// How a preset looks, its key, and its parts.
pub(super) fn common(value: &Value, keep_hotkey: bool) -> Map<String, Value> {
    let mut clean = Map::new();
    let mut keep = |key: &str, fine: &dyn Fn(&str) -> bool| {
        if value[key].as_str().is_some_and(fine) {
            clean.insert(key.into(), value[key].clone());
        }
    };
    keep("icon", &is_icon);
    keep("color", &is_color);
    keep("hotkey", &|text| {
        keep_hotkey && (1..=40).contains(&text.len())
            && text.bytes().all(|byte| byte.is_ascii_alphanumeric() || b"_+".contains(&byte))
    });
    if value["showOnBar"].is_boolean() {
        clean.insert("showOnBar".into(), value["showOnBar"].clone());
    }
    if value["parts"].is_object() {
        let parts: Map<_, _> = PARTS.iter()
            .filter(|part| value["parts"][**part].is_boolean())
            .map(|part| ((*part).to_owned(), value["parts"][*part].clone()))
            .collect();
        clean.insert("parts".into(), parts.into());
    }
    clean
}
/// Both of the above, the way a character's own preset is saved.
pub(super) fn character_preset(value: &Value) -> Value {
    let mut preset = snapshot(value);
    preset.extend(common(value, true));
    preset.into()
}

fn packet(value: &Value, extra: &[&str]) -> Option<Value> {
    let offset = whole(&value["off"], 0, 64)?;
    let hex = value["hex"].as_str()?;
    if hex.len() > 512 || !hex.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    let mut clean = json!({"off":offset,"hex":hex.to_lowercase()});
    for key in extra {
        if let Some(number) = whole(&value[*key], -LARGE * 2, LARGE * 2) {
            clean[*key] = json!(number);
        }
    }
    Some(clean)
}
/// The packets the mod learned from the game.
pub(super) fn learned(value: &Value) -> Value {
    let list = |key: &str, most: usize| -> Map<String, Value> {
        value[key].as_object().into_iter().flatten()
            .filter(|(id, _)| digits(id, most))
            .filter_map(|(id, saved)| Some((id.clone(), packet(saved, &[])?)))
            .collect()
    };
    json!({
        "epPages": list("epPages", 2),
        "epTemplate": packet(&value["epTemplate"], &["delta"]),
        "polish": list("polish", 10),
        "polishTemplate": packet(&value["polishTemplate"], &["idOff", "groupOff", "group"]),
        "polishListRequest": packet(&value["polishListRequest"], &[]),
    })
}

fn in_name(letter: char) -> bool {
    letter.is_ascii_alphanumeric() || "_-ёЁ".contains(letter) || ('а'..='я').contains(&letter) || ('А'..='Я').contains(&letter)
}
pub fn valid_name(name: &str) -> bool {
    (1..=NAME_MAX).contains(&name.chars().count()) && name.chars().all(in_name)
}
fn clean_name(name: &str, most: usize) -> String {
    name.chars().map(|letter| if in_name(letter) { letter } else { '_' }).take(most).collect()
}
/// The name itself if it is free, or name-2, name-3 and so on.
pub(super) fn unique_name(name: &str, taken: impl Fn(&str) -> bool) -> Option<String> {
    let mut base = clean_name(name, NAME_MAX);
    if base.is_empty() {
        base = "preset".into();
    }
    if !taken(&base) {
        return Some(base);
    }
    (2..1000).find_map(|number| {
        let end = format!("-{number}");
        let name = base.chars().take(NAME_MAX - end.len()).collect::<String>() + &end;
        (!taken(&name)).then_some(name)
    })
}
/// Reads a preset file. The error is a text for `Language::text`.
pub(super) fn parse(text: &str) -> Result<Value, &'static str> {
    if text.len() as u64 > MAX_FILE {
        return Err("Файл слишком большой.");
    }
    let data: Value = serde_json::from_str(text.trim_start_matches('\u{feff}'))
        .map_err(|_| "Это не файл пресетов: не удалось прочитать JSON.")?;
    if !data["format"].as_str().is_some_and(|format| [FORMAT, "build-switcher"].contains(&format)) {
        return Err("Это не файл пресетов Preset Switch.");
    }
    if whole(&data["version"], 1, VERSION).is_none() {
        return Err("Файл сделан более новой версией мода. Обновите мод.");
    }
    if !data["kind"].as_str().is_some_and(|kind| ["backup", "preset"].contains(&kind)) {
        return Err("Это не файл пресетов Preset Switch.");
    }
    Ok(data)
}
/// What to call a new file: a backup, or one preset.
pub fn file_name(preset: Option<&str>) -> String {
    let now = chrono::Local::now().format("%Y-%m-%d_%H-%M");
    match preset {
        None => format!("presets-backup_{now}.json"),
        Some(name) => {
            let name = clean_name(name, 30);
            format!("preset_{}_{now}.json", if name.is_empty() { "preset" } else { &name })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_strange_file_leaves_only_known_values() {
        let dirty = json!({
            "savedAt": 5, "crests": [1, 0, "2", 3.5, 7], "epPreset": 99, "polish": {"4": 9, "x": 1, "5": 0},
            "equip": {"1": {"id": 5, "dbid": 77, "crystals": [1, -1], "evil": 1}, "body": {"dbid": "1"}, "3": {"dbid": "x"}},
            "servants": [{"id": 1, "dbid": "2", "type": 50}, {"dbid": "3"}], "cardPreset": 2, "more": true,
            "icon": "../x", "color": "#12345G", "hotkey": "Ctrl+F1", "showOnBar": 1, "parts": {"equip": false, "odd": true}
        });
        assert_eq!(character_preset(&dirty), json!({
            "savedAt": 5, "crests": [1, 7], "polish": {"4": 9},
            "equip": {"1": {"id": 5, "dbid": "77", "passivitySet": 0, "crystals": [1], "name": null}},
            "servants": [{"id": 1, "dbid": "2", "type": 0, "name": ""}], "cardPreset": 2,
            "hotkey": "Ctrl+F1", "parts": {"equip": false}
        }));
        assert_eq!(learned(&json!({"epPages": {"1": {"off": 12, "hex": "AB"}, "x": {}}, "epTemplate": {"off": 4, "hex": "zz"}})),
            json!({"epPages": {"1": {"off": 12, "hex": "ab"}}, "epTemplate": null, "polish": {}, "polishTemplate": null, "polishListRequest": null}));
    }
    #[test]
    fn names_are_kept_short_and_free() {
        assert_eq!(unique_name("Танк", |_| false).unwrap(), "Танк");
        assert_eq!(unique_name("a b", |name| name == "a_b").unwrap(), "a_b-2");
        let long = "x".repeat(24);
        assert_eq!(unique_name(&long, |name| name == long).unwrap(), format!("{}-2", "x".repeat(22)));
        assert_eq!(unique_name("", |_| false).unwrap(), "preset");
        assert_eq!(unique_name("a", |_| true), None);
        assert!(valid_name("Ёж_1-a") && !valid_name("") && !valid_name("a b") && !valid_name(&"x".repeat(25)));
    }
    #[test]
    fn only_preset_files_are_read() {
        let file = |format: &str, version: i64, kind: &str| parse(&json!({"format":format,"version":version,"kind":kind}).to_string());
        assert!(file("preset-switch", 1, "backup").is_ok() && file("build-switcher", 1, "preset").is_ok());
        assert_eq!(file("preset-switch", 2, "backup").unwrap_err(), "Файл сделан более новой версией мода. Обновите мод.");
        for bad in [file("x", 1, "backup"), file("preset-switch", 1, "x"), parse("[]")] {
            assert_eq!(bad.unwrap_err(), "Это не файл пресетов Preset Switch.");
        }
        assert!(parse("{").is_err());
    }
}
