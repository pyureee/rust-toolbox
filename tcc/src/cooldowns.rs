//! The cooldown window: which skills to show and how long they need (`CooldownWindowViewModel`).
//!
//! In fixed mode the player picks two rows of skills that are always shown; everything else appears while it cools down.
//! In normal mode nothing is fixed: short and long cooldowns have a row each. Each class has its own rows, kept in
//! `resources/config/skills/<class>-skills.json` just as TCC writes them.
use crate::{enums::*, files, skill::{Cooldown, Skill}, Event, Module, Packet, Read, Tcc, WindowId};
use serde::{Deserialize, Serialize};
use std::{collections::HashSet, path::PathBuf, sync::Arc};

#[derive(Clone, Debug, Default)]
pub struct State {
    /// The two rows of fixed skills.
    pub main: Vec<Cooldown>, pub secondary: Vec<Cooldown>,
    /// Skills without a place that are cooling down (fixed mode).
    pub other: Vec<Cooldown>,
    pub items: Vec<Cooldown>,
    /// Skills that must never appear, although they are not fixed.
    pub hidden: Vec<Cooldown>,
    /// The rows of normal mode: under 40 seconds, and the rest.
    pub short: Vec<Cooldown>, pub long: Vec<Cooldown>,
    /// The skill configuration is open: the window must be visible and take the mouse whatever its settings say.
    pub config_open: bool,
    /// Whose rows these are.
    class: Class,
    was_enabled: Option<bool>,
}
pub const MODULE: Module = Module {
    packets: &["S_START_COOLTIME_SKILL", "S_START_COOLTIME_ITEM", "S_DECREASE_COOLTIME_SKILL", "S_CREST_MESSAGE",
        "S_ABNORMALITY_BEGIN", "S_ABNORMALITY_REFRESH", "S_ABNORMALITY_END"],
    on_packet, on_event, on_tick, ..Module::new("cooldowns")
};
const LONG_SKILL_MS: u64 = 40_000;
const FOREVER: u32 = i32::MAX as u32;
/// Menma's brooch says it is ready far too early.
const MENMA_BROOCH: u32 = 98_150_023;

/// The rows a skill can have a fixed place in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fixed { Main, Secondary }
impl State {
    pub fn row(&self, row: Fixed) -> &Vec<Cooldown> { match row { Fixed::Main => &self.main, Fixed::Secondary => &self.secondary } }
    fn row_mut(&mut self, row: Fixed) -> &mut Vec<Cooldown> { match row { Fixed::Main => &mut self.main, Fixed::Secondary => &mut self.secondary } }
    /// Everything that may be counting down.
    pub fn all(&self) -> impl Iterator<Item = &Cooldown> {
        self.main.iter().chain(&self.secondary).chain(&self.other).chain(&self.items).chain(&self.short).chain(&self.long)
    }
    fn fixed_mut(&mut self, icon: &str) -> Option<&mut Cooldown> { self.main.iter_mut().chain(&mut self.secondary).find(|c| c.skill.icon == icon) }
}

// ---- what the game says
fn on_packet(t: &mut Tcc, p: &Packet) {
    let me = t.game.me.class;
    match p.name {
        "S_START_COOLTIME_SKILL" => {
            let id = p.skill("skill");
            let Some(skill) = t.db.skill(id, me).or_else(|| t.db.skill(id, Class::Common)).filter(|s| passes(s, me)).cloned() else { return };
            let ms = match p.u32("cooldown") { ms if ms > 0 && skill.id == MENMA_BROOCH => 180_000, ms => ms };
            route(t, skill, ms, CooldownType::Skill, CooldownMode::Normal);
        }
        // The game counts items in seconds.
        "S_START_COOLTIME_ITEM" => if let Some(skill) = item_skill(t, p.u32("item")) {
            route(t, skill, p.u32("cooldown").saturating_mul(1000), CooldownType::Item, CooldownMode::Normal);
        },
        "S_DECREASE_COOLTIME_SKILL" => if let Some(skill) = t.db.skill(p.skill("skill"), me).filter(|s| passes(s, me)).cloned() { change(t, &skill, p.u32("cooldown")); },
        "S_CREST_MESSAGE" => if p.u32("type") == 6 {
            if let Some(skill) = t.db.skill(p.u32("skill"), me).filter(|s| passes(s, me)).cloned() { reset_skill(t, &skill); }
        },
        "S_ABNORMALITY_BEGIN" => if t.game.is_me(p.u64("source")) || t.game.is_me(p.u64("target")) { check_passivity(t, p.u32("id"), p.u32("duration")); },
        "S_ABNORMALITY_REFRESH" => if t.game.is_me(p.u64("target")) { check_passivity(t, p.u32("id"), p.u32("duration")); },
        "S_ABNORMALITY_END" => if t.game.is_me(p.u64("target")) { check_passivity(t, p.u32("id"), 0); },
        _ => {}
    }
}
/// `Pass`: mounts, event items and skills marked as off are never shown.
fn passes(skill: &Skill, me: Class) -> bool {
    !matches!(skill.detail.as_str(), "off" | "mount" | "eventseed") && !(skill.id == 245_109 && me == Class::Valkyrie) && skill.class != Class::None
}
fn check_passivity(t: &mut Tcc, id: u32, duration: u32) {
    if t.settings.ethical_mode { return; }
    let known = crate::db::passivity_cooldown(id);
    let fixed = |t: &Tcc| t.cooldowns.main.iter().chain(&t.cooldowns.secondary).any(|c| c.kind == CooldownType::Passive && c.skill.id == id);
    if known.is_none() && !fixed(t) { return; }
    let Some(skill) = t.db.abnormality(id).filter(|a| a.can_show()).map(|a| Skill::new(id, Class::Common, &a.name, "", &a.icon)) else { return };
    // Without a known cooldown the time of the effect itself has to do.
    route(t, skill, known.map_or(duration, |seconds| seconds * 1000), CooldownType::Passive, CooldownMode::Normal);
}
fn item_skill(t: &Tcc, id: u32) -> Option<Skill> { t.db.item(id).map(|item| Skill::new(id, Class::Common, &item.name, "", &item.icon)) }
fn route(t: &mut Tcc, skill: Skill, ms: u32, kind: CooldownType, mode: CooldownMode) {
    if ms == 0 { return remove(t, &skill); }
    if ms >= FOREVER { return; }
    let mut cooldown = Cooldown::of(skill, kind);
    cooldown.start_mode(ms as u64, mode, t.now);
    add_or_refresh(t, cooldown);
}

fn on_event(t: &mut Tcc, event: &Event) {
    match event {
        Event::LoggedIn => { clear(t); load(t, t.game.me.class); }
        Event::DbLoaded => if t.game.logged && t.game.me.class != Class::None { clear(t); load(t, t.game.me.class); },
        Event::LoggedOut | Event::Disconnected => { save(t); clear(t); }
        Event::Settings => {
            let enabled = t.settings.cooldown_window_settings.enabled;
            if t.cooldowns.was_enabled.replace(enabled).is_some_and(|was| was != enabled) && t.game.logged { save(t); clear(t); load(t, t.game.me.class); }
        }
        _ => {}
    }
}
fn on_tick(t: &mut Tcc) {
    let (now, state) = (t.now, &mut t.cooldowns);
    state.was_enabled.get_or_insert(t.settings.cooldown_window_settings.enabled);
    let mut changed = false;
    for cooldown in state.main.iter_mut().chain(&mut state.secondary) { changed |= cooldown.take_ended(now); }
    // What isn't fixed goes away once it is ready. A countdown before the cooldown stays: the skill is still to be used.
    for row in [&mut state.other, &mut state.items, &mut state.short, &mut state.long] {
        let before = row.len();
        row.retain(|c| c.mode == CooldownMode::Pre || !c.is_available(now));
        changed |= row.len() != before;
    }
    if changed { t.touch(WindowId::Cooldowns); }
}

// ---- countdowns
fn enabled(t: &Tcc) -> bool { t.settings.cooldown_window_settings.enabled }
fn fixed_mode(t: &Tcc) -> bool { t.settings.cooldown_window_settings.mode == CooldownBarMode::Fixed }
/// `FindAndUpdate`.
fn put(list: &mut Vec<Cooldown>, cooldown: Cooldown, now: i64) {
    match list.iter_mut().find(|c| c.skill.icon == cooldown.skill.icon) {
        None => list.push(cooldown),
        Some(old) if old.mode == CooldownMode::Pre && cooldown.mode == CooldownMode::Normal => old.start_as(&cooldown, now),
        Some(old) => old.refresh_skill(cooldown.skill.id, cooldown.duration, cooldown.mode, now),
    }
}
/// Show this countdown wherever the player's layout puts it.
pub fn add_or_refresh(t: &mut Tcc, cooldown: Cooldown) {
    if !enabled(t) || t.cooldowns.hidden.iter().any(|c| c.skill.icon == cooldown.skill.icon) { return; }
    let (now, fixed, state) = (t.now, fixed_mode(t), &mut t.cooldowns);
    let item = cooldown.kind == CooldownType::Item;
    if fixed {
        if let Some(place) = state.fixed_mut(&cooldown.skill.icon) { place.start_as(&cooldown, now); }
        else { put(if item { &mut state.items } else { &mut state.other }, cooldown, now); }
    } else if item { put(&mut state.items, cooldown, now); }
    else if cooldown.duration < LONG_SKILL_MS { put(&mut state.short, cooldown, now); }
    else { refresh_long(state, cooldown, now); }
    t.touch(WindowId::Cooldowns);
}
/// A long cooldown stays in the short row if it is there already.
fn refresh_long(state: &mut State, cooldown: Cooldown, now: i64) {
    let icon = &cooldown.skill.icon;
    match state.long.iter_mut().chain(&mut state.short).find(|c| c.skill.icon == *icon) {
        Some(old) => old.refresh_skill(cooldown.skill.id, cooldown.duration, cooldown.mode, now),
        None => state.long.push(cooldown),
    }
}
/// Change how long a skill still needs.
pub fn change(t: &mut Tcc, skill: &Skill, ms: u32) {
    if !enabled(t) { return; }
    let (now, fixed, state) = (t.now, fixed_mode(t), &mut t.cooldowns);
    if fixed {
        if state.hidden.iter().any(|c| c.skill.icon == skill.icon) { return; }
        let State { main, secondary, other, .. } = state;
        let place = main.iter_mut().chain(secondary).find(|c| c.skill.icon == skill.icon).or_else(|| other.iter_mut().find(|c| c.skill.name == skill.name));
        if let Some(place) = place { place.refresh_skill(skill.id, ms as u64, CooldownMode::Normal, now); }
    } else {
        let started = || Cooldown::running(skill.clone(), ms as u64, CooldownType::Skill, CooldownMode::Normal, now);
        if ms as u64 >= LONG_SKILL_MS { refresh_long(state, started(), now); }
        else if let Some(old) = state.short.iter_mut().find(|c| c.skill.icon == skill.icon) { old.refresh_skill(skill.id, ms as u64, CooldownMode::Normal, now); }
        // Later parts of a skill don't show the whole skill.
        else if ms > 0 && skill.id % 10 == 0 { state.short.push(started()); }
    }
    t.touch(WindowId::Cooldowns);
}
pub fn remove(t: &mut Tcc, skill: &Skill) {
    if !enabled(t) { return; }
    let (now, fixed, state) = (t.now, fixed_mode(t), &mut t.cooldowns);
    if fixed {
        if let Some(place) = state.fixed_mut(&skill.icon) { place.refresh_skill(skill.id, 0, CooldownMode::Normal, now); }
        else if let Some(index) = state.items.iter().position(|c| c.skill.icon == skill.icon) { state.items.remove(index); }
        else if let Some(index) = state.other.iter().position(|c| c.skill.name == skill.name) { state.other.remove(index); }
        else { return; }
    } else {
        state.long.retain(|c| c.skill.icon != skill.icon);
        state.short.retain(|c| c.skill.icon != skill.icon);
        state.items.retain(|c| c.skill.name != skill.name);
    }
    t.touch(WindowId::Cooldowns);
}
/// A proc made the skill ready again.
pub fn reset_skill(t: &mut Tcc, skill: &Skill) {
    if !enabled(t) || !fixed_mode(t) { return; }
    let Some(place) = t.cooldowns.fixed_mut(&skill.icon) else { return };
    place.proc_reset();
    t.touch(WindowId::Cooldowns);
}
/// Show how long a skill can still be used before it goes on cooldown (`PrecooldownStarted`).
pub fn start_precooldown(t: &mut Tcc, skill: &Skill, ms: u32) { route(t, skill.clone(), ms, CooldownType::Skill, CooldownMode::Pre); }
/// `ClearSkills`.
pub fn clear(t: &mut Tcc) {
    t.cooldowns = State { config_open: t.cooldowns.config_open, was_enabled: t.cooldowns.was_enabled, ..State::default() };
    t.touch(WindowId::Cooldowns);
    t.touch(WindowId::SkillConfig);
}

// ---- the player's layout
/// Something that can be dragged into a row.
#[derive(Clone, Debug, PartialEq)]
pub enum Dragged { Skill(Skill), Item(u32), Effect(u32) }
fn dragged(t: &Tcc, what: &Dragged) -> Option<Cooldown> {
    let (skill, kind) = match what {
        Dragged::Skill(skill) => (skill.clone(), CooldownType::Skill),
        Dragged::Item(id) => (item_skill(t, *id)?, CooldownType::Item),
        Dragged::Effect(id) => (Skill::from_abnormality(t.db.abnormality(*id)?, Class::None), CooldownType::Passive),
    };
    Some(Cooldown::of(skill, kind))
}
/// Give a skill a fixed place, unless the row has it already (`SkillDropHandler`).
pub fn fix(t: &mut Tcc, what: &Dragged, row: Fixed, index: usize) {
    let Some(cooldown) = dragged(t, what) else { return };
    let list = t.cooldowns.row_mut(row);
    if !list.iter().any(|c| c.skill.icon == cooldown.skill.icon) { list.insert(index.min(list.len()), cooldown); }
    t.touch(WindowId::Cooldowns);
    save(t);
}
/// Move a fixed skill to another place, counted without the skill itself, or into the other row.
pub fn move_fixed(t: &mut Tcc, from: (Fixed, usize), to: (Fixed, usize)) {
    let state = &mut t.cooldowns;
    let Some(icon) = state.row(from.0).get(from.1).map(|c| c.skill.icon.clone()) else { return };
    if from.0 != to.0 && state.row(to.0).iter().any(|c| c.skill.icon == icon) { return; }
    let cooldown = state.row_mut(from.0).remove(from.1);
    let list = state.row_mut(to.0);
    list.insert(to.1.min(list.len()), cooldown);
    t.touch(WindowId::Cooldowns);
    save(t);
}
/// `DeleteFixedSkill`.
pub fn unfix(t: &mut Tcc, row: Fixed, icon: &str) {
    let list = t.cooldowns.row_mut(row);
    let Some(index) = list.iter().position(|c| c.skill.icon == icon) else { return };
    list.remove(index);
    t.touch(WindowId::Cooldowns);
    save(t);
}
/// The hide button of a skill that isn't fixed (`AddHiddenSkill`).
pub fn hide_running(t: &mut Tcc, icon: &str) {
    let state = &mut t.cooldowns;
    let Some(cooldown) = [&state.other, &state.items, &state.short, &state.long].into_iter().flatten().find(|c| c.skill.icon == icon).cloned() else { return };
    for row in [&mut state.other, &mut state.items, &mut state.short, &mut state.long] { row.retain(|c| c.skill.icon != icon); }
    state.hidden.push(Cooldown::of(cooldown.skill, cooldown.kind));
    t.touch(WindowId::Cooldowns);
    t.touch(WindowId::SkillConfig);
    save(t);
}
/// Dropped on the list of hidden skills (`HiddenSKillsDragHandler`).
pub fn hide_dragged(t: &mut Tcc, what: &Dragged) {
    let Some(cooldown) = dragged(t, what) else { return };
    if t.cooldowns.hidden.iter().any(|c| c.skill.icon == cooldown.skill.icon) { return; }
    t.cooldowns.hidden.push(cooldown);
    t.touch(WindowId::SkillConfig);
    save(t);
}
/// `RemoveHiddenSkill`.
pub fn unhide(t: &mut Tcc, icon: &str) {
    let Some(index) = t.cooldowns.hidden.iter().position(|c| c.skill.icon == icon) else { return };
    t.cooldowns.hidden.remove(index);
    t.touch(WindowId::SkillConfig);
    save(t);
}
/// The configuration window opened or closed (`SkillConfigWindow.ShowWindow`, `HideWindow`).
pub fn set_config_open(t: &mut Tcc, open: bool) {
    if std::mem::replace(&mut t.cooldowns.config_open, open) == open { return; }
    if !open { save(t); }
    t.touch_all();
}
/// The button of the window and its shortcut (`OnShowSkillConfigHotkeyPressed`).
pub fn toggle_config(t: &mut Tcc) { if t.game.logged { t.ui(crate::UiAction::Toggle(WindowId::SkillConfig)); } }

/// Every skill the class can put in its rows, one per icon (`SkillsForClass`).
pub fn skills_for_class(t: &Tcc) -> Vec<Skill> {
    let class = t.game.me.class;
    let of = |class| t.db.skills.get(&class).into_iter().flat_map(|skills| skills.values());
    let mut icons = HashSet::new();
    let own = of(class).filter(|s| !ignored(class).iter().any(|name| s.icon.strip_prefix("icon_skills.") == Some(name)) && icons.insert(&s.icon));
    let mut skills: Vec<Skill> = own.cloned().collect();
    skills.extend(of(Class::Common).filter(|s| !matches!(s.detail.as_str(), "mount" | "eventseed")).cloned());
    skills
}

/// A layout file, exactly as TCC saves it (`CooldownConfigData`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
struct Saved { main: Vec<Entry>, secondary: Vec<Entry>, hidden: Vec<Entry> }
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Entry { id: u32, #[serde(rename = "Type", default = "skill_type")] kind: CooldownType }
fn skill_type() -> CooldownType { CooldownType::Skill }
impl Saved {
    fn of(state: &State) -> Self {
        let list = |list: &[Cooldown]| list.iter().map(|c| Entry { id: c.skill.id, kind: c.kind }).collect();
        Self { main: list(&state.main), secondary: list(&state.secondary), hidden: list(&state.hidden) }
    }
    fn standard(class: Class) -> Self {
        let (main, secondary, hidden) = standard(class);
        let list = |ids: &[u32]| ids.iter().map(|id| Entry { id: *id, kind: CooldownType::Skill }).collect();
        Self { main: list(main), secondary: list(secondary), hidden: list(hidden) }
    }
}
fn path(t: &Tcc, class: Class) -> PathBuf { t.folder.join("resources/config/skills").join(format!("{}-skills.json", class.name().to_lowercase())) }
/// `LoadConfig`: the player's rows for this class, or TCC's own.
pub fn load(t: &mut Tcc, class: Class) {
    // Without names nothing could be found, and saving would then lose the layout.
    if class == Class::None || !t.db.is_loaded() { return; }
    let path = path(t, class);
    let saved = match std::fs::read_to_string(&path) {
        Ok(text) => match serde_json::from_str(text.trim_start_matches('\u{feff}')) {
            Ok(saved) => saved,
            Err(error) => {
                // Keep the unreadable file for the player instead of writing over it.
                let _ = std::fs::rename(&path, path.with_extension("broken.json"));
                t.log(format!("Could not read {}: {error}", path.display()));
                Saved::standard(class)
            }
        },
        Err(_) => Saved::standard(class),
    };
    let db = Arc::clone(&t.db);
    let find = |entries: Vec<Entry>, t: &Tcc| -> Vec<Cooldown> {
        entries.into_iter().filter_map(|entry| {
            let skill = match entry.kind {
                CooldownType::Skill => db.skill(entry.id, class).or_else(|| db.skill(entry.id, Class::Common))?.clone(),
                CooldownType::Item => item_skill(t, entry.id)?,
                CooldownType::Passive => db.abnormality(entry.id).map(|a| Skill::new(entry.id, Class::Common, &a.name, "", &a.icon))?,
            };
            Some(Cooldown::of(skill, entry.kind))
        }).collect()
    };
    let (main, secondary, hidden) = (find(saved.main, t), find(saved.secondary, t), find(saved.hidden, t));
    t.cooldowns.class = class;
    (t.cooldowns.main, t.cooldowns.secondary, t.cooldowns.hidden) = (main, secondary, hidden);
    t.touch(WindowId::Cooldowns);
    t.touch(WindowId::SkillConfig);
}
/// Write the player's layout for the current class.
pub fn save(t: &mut Tcc) {
    let (state, class) = (&t.cooldowns, t.cooldowns.class);
    if class == Class::None || state.main.is_empty() && state.secondary.is_empty() && state.hidden.is_empty() { return; }
    let written = serde_json::to_vec(&Saved::of(state)).map_err(anyhow::Error::from).and_then(|bytes| files::write(&path(t, class), &bytes));
    if let Err(error) = written { t.log(format!("Could not save the cooldown window's skills: {error:#}")); }
}

/// The rows of someone who never changed them: main, secondary, hidden (`CooldownConfigParser.GetDefaults`).
#[rustfmt::skip]
fn standard(class: Class) -> (&'static [u32], &'static [u32], &'static [u32]) {
    match class {
        Class::Warrior => (&[410100, 300100, 181100, 40100, 280730, 160700, 191000, 400100, 290730], &[420100], &[]),
        Class::Lancer => (&[50100, 30100, 180100, 100100, 131100, 80100, 250100, 280100], &[160700, 220100, 300100], &[]),
        Class::Slayer => (&[21400, 30100, 80100, 120100, 220200, 230900], &[60100], &[]),
        Class::Berserker => (&[31400, 101400, 151200, 240500], &[270100, 80700], &[]),
        Class::Sorcerer => (&[21500, 41500, 120900, 271000, 301000], &[70100, 260100], &[]),
        Class::Archer => (&[31400, 41400, 51000, 81200, 221100, 320300], &[60300, 70700, 360100], &[]),
        Class::Priest => (&[181200, 193200, 220500, 370200, 401000], &[120100, 300800, 330300], &[]),
        Class::Mystic => (&[53100, 423200, 70100, 100100], &[60100, 170100, 280600], &[]),
        Class::Reaper => (&[30300, 50300, 60200, 40300, 100200, 80200, 190100, 120200, 90100], &[230100, 110200, 150300], &[]),
        Class::Gunner => (&[151000, 31100, 71100, 61100, 91000, 430100], &[470100, 110800, 400100, 210300], &[110731]),
        Class::Brawler => (&[41000, 71000, 91000, 81000, 61000, 240100], &[260100, 50900], &[]),
        Class::Ninja => (&[30800, 71000, 141100, 121100, 131000, 61000, 190500, 220100, 210190], &[20100, 53100, 90100], &[]),
        Class::Valkyrie => (&[55500, 115300, 66000, 75800, 96000, 106000, 136100, 166000, 245100, 230100], &[80100, 205800], &[]),
        _ => (&[], &[], &[]),
    }
}
/// Basic attacks and the like, left out of the list of skills to choose from (`IgnoredSkills`).
fn ignored(class: Class) -> &'static [&'static str] {
    match class {
        Class::Archer => &["arrowshot_tex", "webtrap_tex", "focusstance_moveslow_tex"],
        Class::Berserker => &["comboattack_tex", "weapondefence_tex"],
        Class::Brawler => &["comboattack01_tex", "comboattack02_tex", "comboattack03_tex", "comboattack04_tex", "smashattack01_tex", "smashattack02_tex", "smashattack03_tex", "smashattack04_tex", "pet_mushroom_tex", "rampage_tex"],
        Class::Gunner => &["cannonshot_tex", "gatlingshot_tex", "superrocketjump_tex", "command_electricballshot_tex"],
        Class::Lancer => &["comboattack_tex", "defence_tex", "backstep_tex"],
        Class::Mystic => &["elementalshot_tex", "mpsupplycharge_tex", "energiesofrestriction_tex", "energiesofquickness_tex", "energiesofwillpower_tex"],
        Class::Ninja => &["c12_meleecombo"],
        Class::Priest => &["magicshot_tex", "adventgoddess_tex"],
        Class::Reaper => &["comboattack2_tex", "shieldattack_tex", "tornadoprison_tex"],
        Class::Slayer => &["comboattack_tex"],
        Class::Sorcerer => &["fireball_tex", "tornadoprison_tex", "contractofquickness_tex"],
        Class::Valkyrie => &["combo_tex"],
        Class::Warrior => &["comboattack_tex", "twinswordsdefence_tex"],
        _ => &[],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{abnormality::Abnormality, db::{Db, Item}, testing};
    use toolbox_core::codec::{FieldValue as V, SkillId};

    fn warrior(folder: &std::path::Path) -> Tcc {
        let mut db = Db { language: "EU-EN".into(), ..Db::default() };
        let skill = |id: u32, name: &str| (id, Skill::new(id, Class::Warrior, name, "", &format!("icon_skills.s{}_tex", id / 1000)));
        db.skills.insert(Class::Warrior, [skill(410_100, "Blade Draw"), skill(300_100, "Rain of Blows"), skill(420_100, "Scythe"), skill(55_000, "Torrent"),
            skill(55_007, "Torrent"), skill(66_000, "Deadly Will")].into());
        let mount = Skill { detail: "mount".into(), ..Skill::new(5, Class::Common, "Horse", "", "icon_skills.horse_tex") };
        db.skills.insert(Class::Common, [(5, mount), (MENMA_BROOCH, Skill::new(MENMA_BROOCH, Class::Common, "Brooch", "", "icon_items.menma_tex"))].into());
        db.items.insert(77, Item { id: 77, name: "Potion".into(), grade: RareGrade::Common, exp_id: 0, cooldown: 10, icon: "icon_items.potion_tex".into() });
        for (id, name) in [(6001, "Dragon"), (900, "Buff")] {
            db.abnormalities.insert(id, Arc::new(Abnormality { id, name: name.into(), icon: format!("icon_status.a{id}"), is_show: true, ..Abnormality::default() }));
        }
        let mut t = testing::tcc();
        (t.folder, t.db) = (folder.into(), Arc::new(db));
        (t.game.logged, t.game.me.class, t.game.me.entity_id) = (true, Class::Warrior, 1);
        t.event(Event::LoggedIn);
        t
    }
    fn skill(t: &mut Tcc, id: u32, ms: i32) {
        let packet = testing::packet("S_START_COOLTIME_SKILL", t.now, [("skill", V::SkillId(SkillId::from_u64(id as u64))), ("cooldown", V::Int32(ms))]);
        t.packet(&packet);
    }
    fn names(list: &[Cooldown]) -> Vec<&str> { list.iter().map(|c| c.skill.name.as_str()).collect() }

    #[test]
    fn fixed_skills_keep_their_place_and_others_come_and_go() {
        let folder = tempfile::tempdir().unwrap();
        let mut t = warrior(folder.path());
        assert_eq!((names(&t.cooldowns.main), names(&t.cooldowns.secondary)), (vec!["Blade Draw", "Rain of Blows"], vec!["Scythe"]));
        skill(&mut t, 300_100, 5000);
        skill(&mut t, 55_000, 3000);
        skill(&mut t, 5, 3000);
        skill(&mut t, MENMA_BROOCH, 10);
        t.packet(&testing::packet("S_START_COOLTIME_ITEM", t.now, [("item", V::Int32(77)), ("cooldown", V::Int32(10))]));
        assert_eq!((names(&t.cooldowns.other), names(&t.cooldowns.items)), (vec!["Torrent", "Brooch"], vec!["Potion"]));
        assert_eq!((t.cooldowns.main[1].left_ms(t.now), t.cooldowns.other[1].left_ms(t.now), t.cooldowns.items[0].left_ms(t.now)), (5000, 180_000, 10_000));
        t.tick(t.now + 4000);
        assert_eq!((names(&t.cooldowns.other), t.cooldowns.main.len()), (vec!["Brooch"], 2));
        // 0 means: ready.
        skill(&mut t, 300_100, 0);
        assert!(t.cooldowns.main[1].is_available(t.now));
        skill(&mut t, 66_000, 0);
        assert_eq!(names(&t.cooldowns.other), ["Brooch"]);
    }
    #[test]
    fn a_countdown_before_the_cooldown_stays_until_the_skill_is_used() {
        let folder = tempfile::tempdir().unwrap();
        let mut t = warrior(folder.path());
        let torrent = t.db.skill(55_000, Class::Warrior).unwrap().clone();
        start_precooldown(&mut t, &torrent, 1000);
        t.tick(t.now + 2000);
        assert_eq!(t.cooldowns.other[0].mode, CooldownMode::Pre);
        skill(&mut t, 55_000, 3000);
        assert_eq!((t.cooldowns.other[0].mode, t.cooldowns.other[0].left_ms(t.now)), (CooldownMode::Normal, 3000));
        // Part 7 of the skill leaves the whole skill alone.
        let part = t.db.skill(55_007, Class::Warrior).unwrap().clone();
        change(&mut t, &part, 100);
        assert_eq!(t.cooldowns.other[0].left_ms(t.now), 3000);
    }
    #[test]
    fn normal_mode_sorts_by_length() {
        let folder = tempfile::tempdir().unwrap();
        let mut t = warrior(folder.path());
        t.edit_settings(|s| s.cooldown_window_settings.mode = CooldownBarMode::Normal);
        skill(&mut t, 300_100, 5000);
        skill(&mut t, 410_100, 60_000);
        skill(&mut t, 300_100, 50_000);
        assert_eq!((names(&t.cooldowns.short), names(&t.cooldowns.long)), (vec!["Rain of Blows"], vec!["Blade Draw"]));
        assert_eq!(t.cooldowns.short[0].left_ms(t.now), 50_000);
        skill(&mut t, 410_100, 0);
        assert!(t.cooldowns.long.is_empty());
    }
    #[test]
    fn effects_of_gear_have_known_cooldowns_and_others_only_when_fixed() {
        let folder = tempfile::tempdir().unwrap();
        let mut t = warrior(folder.path());
        let begin = |t: &mut Tcc, id: u32| t.packet(&testing::packet("S_ABNORMALITY_BEGIN", t.now, [("target", V::UInt64(1)), ("source", V::UInt64(2)),
            ("id", V::UInt32(id)), ("duration", V::Int64(8000))]));
        begin(&mut t, 6001);
        begin(&mut t, 900);
        assert_eq!((names(&t.cooldowns.other), t.cooldowns.other[0].left_ms(t.now)), (vec!["Dragon"], 60_000));
        fix(&mut t, &Dragged::Effect(900), Fixed::Secondary, 0);
        begin(&mut t, 900);
        assert_eq!((names(&t.cooldowns.secondary), t.cooldowns.secondary[0].left_ms(t.now)), (vec!["Buff", "Scythe"], 8000));
    }
    #[test]
    fn the_layout_is_saved_as_tcc_writes_it_and_read_back() {
        let folder = tempfile::tempdir().unwrap();
        let mut t = warrior(folder.path());
        move_fixed(&mut t, (Fixed::Main, 0), (Fixed::Main, 1));
        move_fixed(&mut t, (Fixed::Secondary, 0), (Fixed::Main, 0));
        fix(&mut t, &Dragged::Item(77), Fixed::Secondary, 9);
        fix(&mut t, &Dragged::Item(77), Fixed::Secondary, 0);
        skill(&mut t, 55_000, 3000);
        hide_running(&mut t, "icon_skills.s55_tex");
        let text = std::fs::read_to_string(folder.path().join("resources/config/skills/warrior-skills.json")).unwrap();
        assert_eq!(text, r#"{"Main":[{"Id":420100,"Type":0},{"Id":300100,"Type":0},{"Id":410100,"Type":0}],"Secondary":[{"Id":77,"Type":1}],"Hidden":[{"Id":55000,"Type":0}]}"#);
        t.event(Event::LoggedOut);
        assert!(t.cooldowns.main.is_empty());
        t.event(Event::LoggedIn);
        assert_eq!((names(&t.cooldowns.main), names(&t.cooldowns.secondary)), (vec!["Scythe", "Rain of Blows", "Blade Draw"], vec!["Potion"]));
        skill(&mut t, 55_000, 3000);
        assert!(t.cooldowns.other.is_empty(), "hidden skills stay away");
        unfix(&mut t, Fixed::Main, "icon_skills.s300_tex");
        unhide(&mut t, "icon_skills.s55_tex");
        assert_eq!((t.cooldowns.main.len(), t.cooldowns.hidden.len()), (2, 0));
    }
    #[test]
    fn the_list_of_skills_has_each_icon_once() {
        let folder = tempfile::tempdir().unwrap();
        let t = warrior(folder.path());
        let skills = skills_for_class(&t);
        assert_eq!(skills.iter().map(|s| s.id).collect::<Vec<_>>(), [55_000, 66_000, 300_100, 410_100, 420_100, MENMA_BROOCH]);
    }
}
