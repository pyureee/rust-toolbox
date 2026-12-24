//! The saved presets. A character has its own ones in `characters[name].builds`. A shared one, in
//! `shared.builds`, is on every character: its look, key and parts are the same everywhere, while each
//! character keeps its own contents in `perChar[name]`.
use super::{svg, text::Language, transfer};
use serde_json::{json, Map, Value};

const CONTENTS: [&str; 8] = ["savedAt", "crests", "epPreset", "polish", "equip", "costume", "servants", "cardPreset"];
const COMMON: [&str; 6] = ["icon", "color", "hotkey", "showOnBar", "parts", "useCrests"];
const PARTS: [&str; 7] = transfer::PARTS;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Scope {
    #[default]
    Character,
    Shared,
}
/// A preset the character can use.
#[derive(Clone, Debug)]
pub(super) struct Entry {
    pub name: String,
    pub scope: Scope,
    /// Its look, and what it holds for this character.
    pub preset: Value,
    /// A shared preset this character hasn't saved yet.
    pub unsaved: bool,
    /// Who saved a shared preset.
    pub characters: Vec<String>,
}

fn pick(from: &Value, keys: &[&str]) -> Map<String, Value> {
    keys.iter().filter_map(|key| Some(((*key).to_owned(), from.get(*key)?.clone()))).collect()
}
/// The presets of a character or the shared ones, made if there are none.
fn builds<'a>(data: &'a mut Value, scope: Scope, me: &str) -> &'a mut Map<String, Value> {
    let holder = match scope {
        Scope::Character => {
            if !data["characters"].is_object() {
                data["characters"] = json!({});
            }
            &mut data["characters"][me]
        }
        Scope::Shared => &mut data["shared"],
    };
    if !holder.is_object() {
        *holder = json!({});
    }
    if !holder["builds"].is_object() {
        holder["builds"] = json!({});
    }
    holder["builds"].as_object_mut().unwrap()
}
fn all_characters(data: &Value) -> impl Iterator<Item = (&String, &Value)> {
    data["characters"].as_object().into_iter().flatten()
}
fn has(holder: &Value, name: &str) -> bool {
    holder["builds"].get(name).is_some_and(|preset| !preset.is_null())
}

pub(super) fn entries(data: &Value, me: Option<&str>) -> Vec<Entry> {
    let own = me.and_then(|me| data["characters"][me]["builds"].as_object()).into_iter().flatten();
    let shared = data["shared"]["builds"].as_object().into_iter().flatten();
    own.map(|(name, preset)| Entry {
        name: name.clone(),
        scope: Scope::Character,
        preset: preset.clone(),
        unsaved: false,
        characters: Vec::new(),
    })
    .chain(shared.map(|(name, preset)| {
        let contents = me.map(|me| &preset["perChar"][me]).filter(|contents| contents.is_object());
        let mut flat = pick(preset, &COMMON);
        flat.extend(contents.map(|contents| pick(contents, &CONTENTS)).into_iter().flatten());
        Entry {
            name: name.clone(),
            scope: Scope::Shared,
            preset: flat.into(),
            unsaved: contents.is_none(),
            characters: preset["perChar"].as_object().map(|all| all.keys().cloned().collect()).unwrap_or_default(),
        }
    }))
    .collect()
}
/// The one with exactly this name, or else with other capital letters.
pub(super) fn entry(data: &Value, me: Option<&str>, name: &str) -> Option<Entry> {
    let mut all = entries(data, me);
    let lower = name.to_lowercase();
    let index = all
        .iter()
        .position(|entry| entry.name == name)
        .or_else(|| all.iter().position(|entry| entry.name.to_lowercase() == lower))?;
    Some(all.swap_remove(index))
}
/// The saved record that holds the look.
fn record<'a>(data: &'a mut Value, me: &str, entry: &Entry) -> &'a mut Value {
    &mut builds(data, entry.scope, me)[&entry.name]
}
pub(super) fn part_on(preset: &Value, part: &str) -> bool {
    match &preset["parts"][part] {
        Value::Null => part != "crests" || preset["useCrests"] != false,
        on => crate::settings::truthy(on),
    }
}
fn all_parts(preset: &Value) -> Value {
    PARTS.iter().map(|part| ((*part).to_owned(), json!(part_on(preset, part)))).collect::<Map<_, _>>().into()
}
pub(super) fn name_taken(data: &Value, me: Option<&str>, name: &str, scope: Scope) -> bool {
    has(&data["shared"], name)
        || match scope {
            Scope::Shared => all_characters(data).any(|(_, character)| has(character, name)),
            Scope::Character => me.is_some_and(|me| has(&data["characters"][me], name)),
        }
}

/// Saves what the character has right now, in a new preset or over an old one.
pub(super) fn save(data: &mut Value, me: &str, name: &str, contents: Map<String, Value>) {
    match entry(data, Some(me), name) {
        Some(old) if old.scope == Scope::Shared => {
            let preset = record(data, me, &old);
            if !preset["perChar"].is_object() {
                preset["perChar"] = json!({});
            }
            preset["perChar"][me] = contents.into();
        }
        old => {
            let mut preset = contents;
            let look = old.as_ref().map(|old| &old.preset).unwrap_or(&Value::Null);
            preset.extend(pick(look, &["icon", "color", "hotkey", "showOnBar"]));
            preset.insert("parts".into(), all_parts(look));
            // Typed with other capital letters, it stays the same preset.
            let name = old.as_ref().map_or(name, |old| &old.name).to_owned();
            builds(data, Scope::Character, me).insert(name, preset.into());
        }
    }
}
pub(super) fn delete(data: &mut Value, me: Option<&str>, name: &str) -> bool {
    let Some(entry) = entry(data, me, name) else { return false };
    builds(data, entry.scope, me.unwrap_or("")).shift_remove(&entry.name).is_some()
}
pub(super) fn rename(data: &mut Value, me: Option<&str>, from: &str, to: &str, language: Language) -> Result<(), String> {
    let entry = entry(data, me, from).ok_or_else(|| language.text("Пресет не найден."))?;
    let (from, to) = (entry.name.as_str(), to.trim());
    if !transfer::valid_name(to) {
        return Err(language.text("Имя: буквы, цифры, «-» и «_», до 24 символов.").into());
    }
    if to != from && name_taken(data, me, to, entry.scope) {
        return Err(language.fill("Пресет «{name}» уже есть.", &[("name", &to)]));
    }
    let list = builds(data, entry.scope, me.unwrap_or(""));
    *list = std::mem::take(list)
        .into_iter()
        .map(|(name, preset)| (if name == from { to.to_owned() } else { name }, preset))
        .collect();
    // The last preset turned on is remembered by its name.
    for (name, character) in data["characters"].as_object_mut().into_iter().flatten() {
        if character["active"] == from && (entry.scope == Scope::Shared || Some(name.as_str()) == me) {
            character["active"] = json!(to);
        }
    }
    Ok(())
}
/// Moves a preset up or down among the ones of its kind.
pub(super) fn shift(data: &mut Value, me: Option<&str>, name: &str, down: bool) -> bool {
    let Some(entry) = entry(data, me, name) else { return false };
    let list = builds(data, entry.scope, me.unwrap_or(""));
    let mut all: Vec<_> = std::mem::take(list).into_iter().collect();
    let index = all.iter().position(|(name, _)| *name == entry.name).unwrap();
    let to = if down { index + 1 } else { index.wrapping_sub(1) };
    let moves = to < all.len();
    if moves {
        all.swap(index, to);
    }
    *list = all.into_iter().collect();
    moves
}
/// Copies a preset next to itself. Its key stays with the first one.
pub(super) fn copy(data: &mut Value, me: Option<&str>, name: &str, to: Option<&str>, now: u64, language: Language) -> Result<String, String> {
    let entry = entry(data, me, name).ok_or_else(|| language.text("Пресет не найден."))?;
    let new = match to {
        Some(to) => {
            let to = to.trim();
            if !transfer::valid_name(to) {
                return Err(language.text("Имя: буквы, цифры, «-» и «_», до 24 символов.").into());
            }
            if name_taken(data, me, to, entry.scope) {
                return Err(language.fill("Пресет «{name}» уже есть.", &[("name", &to)]));
            }
            to.to_owned()
        }
        None => transfer::unique_name(&entry.name, |name| name_taken(data, me, name, entry.scope))
            .ok_or_else(|| language.text("Не удалось подобрать свободное имя."))?,
    };
    let list = builds(data, entry.scope, me.unwrap_or(""));
    let mut copied = list[&entry.name].clone();
    if let Some(copied) = copied.as_object_mut() {
        copied.shift_remove("hotkey");
        copied.entry("savedAt").or_insert(json!(now));
    }
    let mut all = Map::new();
    for (name, preset) in std::mem::take(list) {
        let here = name == entry.name;
        all.insert(name, preset);
        if here {
            all.insert(new.clone(), copied.take());
        }
    }
    *list = all;
    Ok(new)
}
/// Makes a preset shared, or gives each character who saved it a preset of their own.
pub(super) fn set_scope(data: &mut Value, me: &str, name: &str, scope: Scope, language: Language) -> Result<(), String> {
    let entry = entry(data, Some(me), name).ok_or_else(|| language.text("Пресет не найден."))?;
    if entry.scope == scope {
        return Ok(());
    }
    let name = entry.name.as_str();
    let taken = |character: &str| {
        Err(language.fill(
            "У персонажа {char} уже есть свой пресет «{name}». Переименуйте один из них.",
            &[("char", &character), ("name", &name)],
        ))
    };
    if scope == Scope::Shared {
        if let Some((other, _)) = all_characters(data).find(|(other, character)| *other != me && has(character, name)) {
            return taken(other);
        }
        let preset = builds(data, Scope::Character, me).shift_remove(name).unwrap_or_default();
        let mut shared = pick(&preset, &COMMON);
        shared.insert("perChar".into(), json!({me: pick(&preset, &CONTENTS)}));
        builds(data, Scope::Shared, me).insert(name.into(), shared.into());
        return Ok(());
    }
    let contents = data["shared"]["builds"][name]["perChar"].as_object().cloned().unwrap_or_default();
    if let Some(other) = contents.keys().find(|other| has(&data["characters"][other.as_str()], name)) {
        return taken(other);
    }
    let shared = builds(data, Scope::Shared, me).shift_remove(name).unwrap_or_default();
    let nobody = contents.is_empty().then(|| (me.to_owned(), json!({})));
    for (character, contents) in contents.into_iter().chain(nobody) {
        let mut preset = pick(&shared, &COMMON);
        preset.extend(contents.as_object().cloned().unwrap_or_default());
        builds(data, Scope::Character, &character).insert(name.into(), preset.into());
    }
    Ok(())
}
/// Changes the look, the key or the parts. The values were checked before.
pub(super) fn update(data: &mut Value, me: Option<&str>, name: &str, patch: &Value) -> bool {
    let Some(entry) = entry(data, me, name) else { return false };
    let preset = record(data, me.unwrap_or(""), &entry);
    for (key, value) in pick(patch, &["icon", "color", "hotkey", "showOnBar"]) {
        preset[key] = value;
    }
    if let Some(changed) = patch["parts"].as_object() {
        let mut parts = if preset["parts"].is_object() { preset["parts"].take() } else { all_parts(preset) };
        for (part, on) in changed {
            parts[part] = on.clone();
        }
        preset["parts"] = parts;
        if let Some(preset) = preset.as_object_mut() {
            preset.shift_remove("useCrests");
        }
    }
    true
}
/// Every preset of every character, and the shared ones.
fn every_preset(data: &mut Value) -> impl Iterator<Item = &mut Value> {
    let Some(data) = data.as_object_mut() else { return Vec::new().into_iter() };
    let mut all = Vec::new();
    for (key, value) in data {
        let holders: Vec<_> = match key.as_str() {
            "characters" => value.as_object_mut().into_iter().flatten().map(|(_, holder)| holder).collect(),
            "shared" => vec![value],
            _ => continue,
        };
        for holder in holders {
            let builds = holder.get_mut("builds").and_then(Value::as_object_mut);
            all.extend(builds.into_iter().flatten().map(|(_, preset)| preset).filter(|preset| preset.is_object()));
        }
    }
    all.into_iter()
}
/// Deletes one of the player's own icons. Presets with it get the usual one. Returns its name.
pub(super) fn delete_icon(data: &mut Value, id: &str) -> Option<String> {
    let icon = data["customIcons"].as_object_mut()?.shift_remove(id)?;
    for preset in every_preset(data) {
        if preset["icon"] == id {
            preset.as_object_mut().unwrap().shift_remove("icon");
        }
    }
    Some(icon["name"].as_str().unwrap_or("").to_owned())
}

fn header(kind: &str, me: Option<&str>) -> Map<String, Value> {
    let now = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    let head = json!({"format":transfer::FORMAT,"version":transfer::VERSION,"kind":kind,
        "modVersion":super::MOD_VERSION,"exportedAt":now,"character":me});
    head.as_object().unwrap().clone()
}
/// Everything, for another computer.
pub(super) fn backup(data: &Value, me: Option<&str>) -> Value {
    let characters: Map<_, _> = all_characters(data)
        .map(|(name, saved)| {
            let builds = if saved["builds"].is_object() { saved["builds"].clone() } else { json!({}) };
            (name.clone(), json!({"builds":builds,"active":saved["active"]}))
        })
        .collect();
    let shared = if data["shared"]["builds"].is_object() { data["shared"]["builds"].clone() } else { json!({}) };
    let mut file = header("backup", me);
    file.insert("characters".into(), characters.into());
    file.insert("shared".into(), json!({"builds":shared}));
    for key in ["customIcons", "learned"] {
        file.insert(key.into(), if data[key].is_object() { data[key].clone() } else { json!({}) });
    }
    file.into()
}
/// One preset, to share. Nothing if this character hasn't saved it.
pub(super) fn share(data: &Value, me: Option<&str>, class: &Value, name: &str) -> Option<Value> {
    let entry = entry(data, me, name).filter(|entry| !entry.unsaved)?;
    let mut preset = Map::from_iter([("name".to_owned(), json!(entry.name))]);
    preset.extend(transfer::common(&entry.preset, false));
    preset.insert("data".into(), transfer::snapshot(&entry.preset).into());
    let mut icons = json!({});
    if let Some((id, icon)) = entry.preset["icon"].as_str().and_then(|id| Some((id, data["customIcons"].get(id)?))) {
        icons[id] = icon.clone();
    }
    let mut file = header("preset", me);
    file.insert("class".into(), class.clone());
    file.insert("preset".into(), preset.into());
    file.insert("icons".into(), icons);
    Some(file.into())
}
/// How many presets a backup holds.
pub(super) fn count(file: &Value) -> usize {
    all_characters(file)
        .map(|(_, holder)| holder)
        .chain([&file["shared"]])
        .filter_map(|holder| holder["builds"].as_object())
        .map(Map::len)
        .sum()
}

/// Adds the presets in a file. Nothing is deleted or replaced: one whose name is taken gets -2, -3 and
/// so on. Returns what to tell the player.
pub(super) fn import(data: &mut Value, me: Option<&str>, class: &Value, file: &Value, language: Language) -> Result<String, String> {
    if file["kind"] == "backup" {
        return Ok(restore(data, file, language));
    }
    let me = me.ok_or_else(|| language.text("Персонаж не определён — зайдите в игру."))?;
    let shared = &file["preset"];
    if !shared.is_object() {
        return Err(language.text("Это не файл пресетов Preset Switch.").into());
    }
    let mut preset = transfer::snapshot(&shared["data"]);
    preset.extend(transfer::common(shared, false));
    let mut notes = Vec::new();
    let mut without = |keys: &[&str]| {
        keys.iter().fold(false, |any, key| preset.shift_remove(*key).is_some_and(|value| !value.as_array().is_some_and(Vec::is_empty)) | any)
    };
    // The items belong to another character.
    if file["character"] != me && without(&["equip", "costume", "servants"]) {
        notes.push(language.text("экипировка, костюмы и помощник другого персонажа не перенесены — сохраните их через «Перезаписать текущим»").to_owned());
    }
    // Every class has its own glyphs and skill options.
    let theirs = file["class"].as_str().unwrap_or("");
    if !theirs.is_empty() && class.as_str().is_some_and(|mine| mine != theirs) && without(&["crests", "polish"]) {
        let theirs: String = theirs.chars().take(30).collect();
        notes.push(language.fill("пресет сделан для другого класса ({cls}): символы и улучшения не перенесены", &[("cls", &theirs)]));
    }
    let wanted = shared["name"].as_str().unwrap_or("");
    let name = transfer::unique_name(wanted, |name| name_taken(data, Some(me), name, Scope::Character))
        .ok_or_else(|| language.text("Не удалось подобрать свободное имя."))?;
    builds(data, Scope::Character, me).insert(name.clone(), preset.into());
    add_icons(data, &file["icons"]);
    let mut text = language.fill("Пресет «{name}» загружен.", &[("name", &name)]);
    if !notes.is_empty() {
        text += &format!(" {}.", notes.join("; "));
    }
    Ok(text)
}
fn restore(data: &mut Value, file: &Value, language: Language) -> String {
    let mut renamed = Vec::new();
    let mut added = 0;
    let mut named = |old: &str, new: &str| {
        added += 1;
        if old != new {
            renamed.push(format!("{old} → {new}"));
        }
    };
    let short = |name: &str| name.chars().take(40).collect::<String>();
    let uses = |holder: &Value, key: &Value| {
        holder["builds"].as_object().into_iter().flatten().any(|(_, preset)| preset["hotkey"] == *key)
    };
    for (character, saved) in all_characters(file) {
        let me = short(character);
        let Some(list) = saved["builds"].as_object().filter(|_| !me.is_empty()) else { continue };
        builds(data, Scope::Character, &me);
        for (old, preset) in list {
            let Some(name) = transfer::unique_name(old, |name| name_taken(data, Some(&me), name, Scope::Character)) else { continue };
            named(old, &name);
            let mut preset = transfer::character_preset(preset);
            let key = preset["hotkey"].clone();
            if !key.is_null() && (uses(&data["characters"][me.as_str()], &key) || uses(&data["shared"], &key)) {
                preset.as_object_mut().unwrap().shift_remove("hotkey");
            }
            builds(data, Scope::Character, &me).insert(name, preset);
        }
        let mine = &mut data["characters"][me.as_str()];
        let active = saved["active"].as_str().filter(|active| has(mine, active));
        if let (false, Some(active)) = (crate::settings::truthy(&mine["active"]), active) {
            mine["active"] = json!(active);
        }
    }
    for (old, preset) in file["shared"]["builds"].as_object().into_iter().flatten().filter(|(_, preset)| preset.is_object()) {
        let Some(name) = transfer::unique_name(old, |name| name_taken(data, None, name, Scope::Shared)) else { continue };
        named(old, &name);
        let mut shared = transfer::common(preset, true);
        let taken = shared.get("hotkey").is_some_and(|key| {
            uses(&data["shared"], key) || all_characters(data).any(|(_, character)| uses(character, key))
        });
        if taken {
            shared.shift_remove("hotkey");
        }
        let contents: Map<_, _> = preset["perChar"].as_object().into_iter().flatten()
            .map(|(character, contents)| (short(character), transfer::snapshot(contents).into()))
            .collect();
        shared.insert("perChar".into(), contents.into());
        builds(data, Scope::Shared, "").insert(name, shared.into());
    }
    // Only the packets that are still missing.
    let theirs = transfer::learned(&file["learned"]);
    let mut learned = 0;
    for list in ["epPages", "polish"] {
        for (id, packet) in theirs[list].as_object().into_iter().flatten() {
            if data["learned"][list][id].is_null() {
                data["learned"][list][id] = packet.clone();
                learned += 1;
            }
        }
    }
    for key in ["epTemplate", "polishTemplate", "polishListRequest"] {
        if data["learned"][key].is_null() && !theirs[key].is_null() {
            data["learned"][key] = theirs[key].clone();
            learned += 1;
        }
    }
    let mut text = language.fill("Загружено пресетов: {n}.", &[("n", &added)]);
    if learned > 0 {
        text += &format!(" {}", language.fill("Выученных пакетов добавлено: {n}.", &[("n", &learned)]));
    }
    if !renamed.is_empty() {
        text += &format!(" {}", language.fill("Переименованы (имя было занято): {list}.", &[("list", &renamed.join(", "))]));
    }
    let icons = add_icons(data, &file["customIcons"]);
    if icons > 0 {
        text += &format!(" {}", language.fill("Своих иконок добавлено: {n}.", &[("n", &icons)]));
    }
    text
}
/// Adds the icons from a file that are what they say they are, and safe.
fn add_icons(data: &mut Value, icons: &Value) -> usize {
    if !data["customIcons"].is_object() {
        data["customIcons"] = json!({});
    }
    let mine = data["customIcons"].as_object_mut().unwrap();
    let mut added = 0;
    for (id, icon) in icons.as_object().into_iter().flatten() {
        let Some(picture) = icon["svg"].as_str().filter(|picture| svg::is_safe(picture)) else { continue };
        if mine.len() >= svg::MOST_ICONS || mine.contains_key(id) || svg::id(picture) != *id {
            continue;
        }
        let name = svg::name(icon["name"].as_str().unwrap_or(""), "icon");
        mine.insert(id.clone(), json!({"name":name,"svg":picture,"tint":crate::settings::truthy(&icon["tint"])}));
        added += 1;
    }
    added
}

#[cfg(test)]
mod tests {
    use super::*;
    const EN: Language = Language::English;

    fn data() -> Value {
        json!({"characters":{"Me":{"builds":{
            "tank":{"savedAt":1,"crests":[1,2],"icon":"shield","hotkey":"F1","useCrests":false},
            "dd":{"savedAt":2,"crests":[3]}, "farm":{"savedAt":3}},"active":"tank"},"Alt":{"builds":{"heal":{}}}},
            "shared":{"builds":{"pvp":{"icon":"sword","perChar":{"Alt":{"crests":[9]}}}}},"customIcons":{},
            "learned":{"epPages":{},"epTemplate":null,"polish":{},"polishTemplate":null,"polishListRequest":null}})
    }
    fn names(data: &Value, me: &str) -> Vec<String> {
        entries(data, Some(me)).into_iter().map(|entry| entry.name).collect()
    }

    #[test]
    fn a_character_sees_its_own_and_the_shared_presets() {
        let data = data();
        assert_eq!(names(&data, "Me"), ["tank", "dd", "farm", "pvp"]);
        let shared = entry(&data, Some("Me"), "PVP").unwrap();
        assert!(shared.unsaved && shared.preset["icon"] == "sword" && shared.preset["crests"].is_null());
        let shared = entry(&data, Some("Alt"), "pvp").unwrap();
        assert!(!shared.unsaved && shared.preset["crests"] == json!([9]));
        assert_eq!(names(&data, "New"), ["pvp"]);
    }
    #[test]
    fn saving_again_keeps_the_look_and_the_parts() {
        let mut data = data();
        let contents = |id: u32| Map::from_iter([("crests".to_owned(), json!([id]))]);
        save(&mut data, "Me", "tank", contents(5));
        let tank = &data["characters"]["Me"]["builds"]["tank"];
        assert_eq!((&tank["crests"], &tank["icon"], &tank["hotkey"], tank.get("savedAt")), (&json!([5]), &json!("shield"), &json!("F1"), None));
        assert_eq!((&tank["parts"]["crests"], &tank["parts"]["equip"]), (&json!(false), &json!(true)));
        save(&mut data, "Me", "pvp", contents(6));
        assert_eq!(data["shared"]["builds"]["pvp"]["perChar"], json!({"Alt":{"crests":[9]},"Me":{"crests":[6]}}));
        save(&mut data, "Me", "TANK", contents(7));
        save(&mut data, "Me", "new", contents(8));
        assert_eq!(names(&data, "Me"), ["tank", "dd", "farm", "new", "pvp"]);
        assert_eq!(data["characters"]["Me"]["builds"]["tank"]["crests"], json!([7]));
    }
    #[test]
    fn presets_are_renamed_moved_copied_and_deleted_in_place() {
        let mut data = data();
        let me = Some("Me");
        rename(&mut data, me, "tank", " wall ", EN).unwrap();
        assert_eq!((names(&data, "Me"), &data["characters"]["Me"]["active"]), (["wall", "dd", "farm", "pvp"].map(String::from).to_vec(), &json!("wall")));
        assert_eq!(rename(&mut data, me, "wall", "dd", EN).unwrap_err(), "Preset \"dd\" already exists.");
        assert!(rename(&mut data, me, "wall", "a b", EN).is_err());
        assert!(!shift(&mut data, me, "wall", false) && shift(&mut data, me, "wall", true) && !shift(&mut data, me, "pvp", true));
        assert_eq!(names(&data, "Me"), ["dd", "wall", "farm", "pvp"]);
        assert_eq!(copy(&mut data, me, "wall", None, 9, EN).unwrap(), "wall-2");
        assert_eq!(copy(&mut data, me, "pvp", Some("pvp2"), 9, EN).unwrap(), "pvp2");
        assert!(copy(&mut data, me, "pvp", Some("heal"), 9, EN).is_err(), "Another character has it");
        assert_eq!(names(&data, "Me"), ["dd", "wall", "wall-2", "farm", "pvp", "pvp2"]);
        let copied = &data["characters"]["Me"]["builds"]["wall-2"];
        assert_eq!((&copied["icon"], copied.get("hotkey")), (&json!("shield"), None));
        assert!(delete(&mut data, me, "wall") && !delete(&mut data, me, "gone"));
        assert_eq!(names(&data, "Me"), ["dd", "wall-2", "farm", "pvp", "pvp2"]);
    }
    #[test]
    fn a_preset_can_be_shared_and_taken_back() {
        let mut data = data();
        let start = data["characters"]["Me"]["builds"]["tank"].clone();
        set_scope(&mut data, "Me", "tank", Scope::Shared, EN).unwrap();
        assert_eq!(names(&data, "Alt"), ["heal", "pvp", "tank"]);
        assert!(entry(&data, Some("Alt"), "tank").unwrap().unsaved);
        set_scope(&mut data, "Me", "tank", Scope::Character, EN).unwrap();
        assert_eq!(data["characters"]["Me"]["builds"]["tank"], start);
        assert_eq!(names(&data, "Alt"), ["heal", "pvp"]);
        builds(&mut data, Scope::Character, "Alt").insert("tank".into(), json!({}));
        assert!(set_scope(&mut data, "Me", "tank", Scope::Shared, EN).unwrap_err().contains("Alt"));
    }
    #[test]
    fn the_first_change_of_a_part_keeps_the_others() {
        let mut data = data();
        update(&mut data, Some("Me"), "tank", &json!({"parts":{"equip":false},"color":"#112233","evil":1}));
        let tank = &data["characters"]["Me"]["builds"]["tank"];
        assert_eq!(tank["parts"], json!({"equip":false,"costume":true,"servant":true,"cards":true,"talents":true,"crests":false,"polish":true}));
        assert_eq!((tank.get("useCrests"), tank.get("evil"), &tank["color"]), (None, None, &json!("#112233")));
    }
    #[test]
    fn a_backup_adds_without_replacing_anything() {
        let source = data();
        let mut file = backup(&source, Some("Me"));
        assert_eq!(count(&file), 5);
        file["learned"]["epPages"]["1"] = json!({"off":4,"hex":"01000000"});
        let mut empty = json!({"characters":{},"shared":{"builds":{}},"customIcons":{},"learned":source["learned"]});
        assert_eq!(import(&mut empty, None, &Value::Null, &file, EN).unwrap(), "Presets loaded: 5. Learned packets added: 1.");
        assert_eq!(names(&empty, "Me"), names(&source, "Me"));
        assert_eq!(empty["characters"]["Me"]["active"], "tank");
        assert_eq!(empty["learned"]["epPages"], file["learned"]["epPages"]);
        // A second time, everything has a new name, and no key is used twice.
        let text = import(&mut empty, None, &Value::Null, &file, EN).unwrap();
        assert!(text.contains("tank → tank-2") && text.contains("pvp → pvp-2"), "{text}");
        assert_eq!(names(&empty, "Me"), ["tank", "dd", "farm", "tank-2", "dd-2", "farm-2", "pvp", "pvp-2"]);
        assert!(empty["characters"]["Me"]["builds"]["tank-2"].get("hotkey").is_none());
    }
    #[test]
    fn one_shared_preset_leaves_out_what_belongs_to_its_owner() {
        let mut data = data();
        let picture = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path d="M0 0h9"/></svg>"##;
        let id = svg::id(picture);
        data["customIcons"][&id] = json!({"name":"Mine","svg":picture,"tint":true});
        data["characters"]["Me"]["builds"]["dd"] = json!({"icon":id,"hotkey":"F2","crests":[3],"equip":{"1":{"id":1,"dbid":"5"}},"servants":[]});
        assert!(share(&data, Some("Me"), &json!("warrior"), "pvp").is_none(), "Not saved yet");
        let file = share(&data, Some("Me"), &json!("warrior"), "dd").unwrap();
        assert_eq!((&file["class"], file["preset"].get("hotkey")), (&json!("warrior"), None));

        let mut other = json!({"characters":{},"shared":{"builds":{}},"customIcons":{}});
        let text = import(&mut other, Some("Alt"), &json!("lancer"), &file, EN).unwrap();
        assert!(text.starts_with("Preset \"dd\" loaded.") && text.contains("warrior"), "{text}");
        assert_eq!(other["characters"]["Alt"]["builds"]["dd"], json!({"icon":id}));
        assert_eq!(other["customIcons"][&id]["name"], "Mine");
        // On the same character everything comes back.
        import(&mut data, Some("Me"), &json!("warrior"), &file, EN).unwrap();
        assert_eq!(data["characters"]["Me"]["builds"]["dd-2"]["equip"]["1"]["dbid"], "5");
        assert!(import(&mut other, None, &Value::Null, &file, EN).is_err());

        assert_eq!(delete_icon(&mut data, &id).unwrap(), "Mine");
        assert!(data["characters"]["Me"]["builds"]["dd"].get("icon").is_none());
    }
}
