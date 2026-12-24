//! The mod's work in the game.
//!
//! Some of the packets aren't described anywhere. The mod learns those: when the player switches a
//! talent page or a skill option in the game, it keeps what the game sent and sends the same later.
mod commands;
mod hotkeys;
mod stage;
mod store;
mod switch;
mod tasks;
mod view;
mod wire;

use crate::{
    options, svg, text, transfer, Action, Current, Learned, Level, Preset, Report, Scope, Source, Thing, View, ID, MOD_VERSION,
};
use anyhow::{Context, Result};
use indexmap::IndexMap;
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, HashMap},
    fmt::Display,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc, Mutex, MutexGuard, Weak,
    },
};
use stage::Stage;
use tasks::{Awaited, Reply, Task};
use text::Language;
use toolbox_plugin::{
    chat::Chat,
    client_data,
    game_model::{Container, Model},
    ports::{Millis, Port, Services},
    query::{Broker, WakeRegistration},
    runtime::{Owner, Runtime},
    settings::{Bank, Settings},
    Dispatch, FieldValue, HookFilter, HookOptions, Name, RawHookOutcome,
};
use wire::Wire;

/// 1 weapon, 3 body, 4 hands, 5 feet, 6-7 earrings, 8-9 rings, 10 necklace, 11 underwear, 12 head,
/// 13 mask, 19 belt, 20 brooch, 22-23 relics.
const GEAR: [u32; 16] = [1, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 19, 20, 22, 23];
/// 14 head, 15 face, 16 weapon skin, 17 costume, 18 back, 21 footprints.
const COSTUMES: [u32; 6] = [14, 15, 16, 17, 18, 21];

type Fields = BTreeMap<Name, FieldValue>;

#[derive(Clone, Debug)]
struct Servant {
    id: i64,
    dbid: String,
    kind: i64,
    name: String,
}
/// What the game sent when the player chose a skill option, until the server answers.
struct Chosen {
    packet: Value,
    option: Option<i64>,
    timer: u64,
}
/// Everything the game told so far.
#[derive(Default)]
struct State {
    /// Glyphs and whether they are on. Nothing until the server sent the list.
    crests: Option<BTreeMap<i64, bool>>,
    /// The server refused the last list of glyphs.
    crests_refused: bool,
    page: Option<i64>,
    /// The option that is on in every group, or 0.
    polish: Option<IndexMap<i64, i64>>,
    polish_groups: HashMap<i64, i64>,
    chosen_page: Option<Value>,
    chosen_option: Option<Chosen>,
    /// The servants that are out, by their id in the game.
    servants: IndexMap<u64, Servant>,
    servant_counter: i32,
    card_preset: Option<i64>,
    /// When the switch that is running began.
    busy: Option<u64>,
    summon_on_load: bool,
    /// The windows were opened once already.
    opened: bool,
    report: Option<Report>,
    names: HashMap<(&'static str, i64), String>,
    keys: Vec<(String, String)>,
    taken_keys: Vec<String>,
    /// When the windows get their news.
    push_at: Option<u64>,
    awaited: Vec<Awaited>,
    test_since: Option<u64>,
    logged_report: u64,
}
/// Something for the game, sent as soon as the connection is at hand.
enum Out {
    Packet(Vec<u8>),
    Event(&'static str, u32, Value),
    Say(String),
}
/// Worn right now.
struct Worn {
    id: i64,
    item: wire::Item,
    name: Option<String>,
}

/// The windows of every connection. One disappears with its connection.
static STAGES: Mutex<Vec<Weak<Stage>>> = Mutex::new(Vec::new());

struct Mod {
    this: Weak<Mod>,
    state: Mutex<State>,
    tasks: Mutex<Vec<Task>>,
    out: Mutex<Vec<Out>>,
    /// Something happened, so a task may go on.
    work: AtomicBool,
    /// Tasks waiting for the game's data files.
    asking: AtomicUsize,
    debug: Arc<AtomicBool>,
    sniffer: Mutex<Option<u64>>,
    stage: Arc<Stage>,
    settings: Arc<Settings>,
    bank: Arc<Bank>,
    chat: Arc<Chat>,
    prefix: String,
    owner: Owner,
    runtime: Runtime,
    model: Arc<Model>,
    client: Option<(Arc<Broker>, u64, WakeRegistration)>,
    wire: Wire,
    clock: Millis,
    folder: PathBuf,
}

fn field(event: &Fields, key: &str) -> i64 {
    match event.get(key) {
        Some(FieldValue::Int32(value)) => (*value).into(),
        Some(value) => value.as_u64().unwrap_or(0) as i64,
        None => 0,
    }
}
fn list<'a>(event: &'a Fields, key: &str) -> impl Iterator<Item = &'a Fields> {
    let items: &[FieldValue] = match event.get(key) {
        Some(FieldValue::Array(items)) => items,
        _ => &[],
    };
    items.iter().filter_map(|item| match item {
        FieldValue::Object(item) => Some(item),
        _ => None,
    })
}
fn is_on(event: &Fields, key: &str) -> bool {
    matches!(event.get(key), Some(FieldValue::Bool(true)))
}
fn int(value: &Value) -> Option<i64> {
    transfer::whole(value, i64::MIN, i64::MAX)
}
/// A saved list that is there and has something in it.
fn filled(value: &Value) -> bool {
    value.as_object().is_some_and(|map| !map.is_empty()) || value.as_array().is_some_and(|list| !list.is_empty())
}

impl Mod {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap()
    }
    fn data(&self) -> Arc<Value> {
        self.settings.data_shared()
    }
    fn language(&self) -> Language {
        Language::of(options::read(&self.data(), "language").as_str())
    }
    fn text(&self, key: &str) -> String {
        self.language().text(key).to_owned()
    }
    fn fill(&self, key: &str, values: &[(&str, &dyn Display)]) -> String {
        self.language().fill(key, values)
    }
    fn me(&self) -> Option<String> {
        self.model.me.snapshot()["name"].as_str().filter(|name| !name.is_empty()).map(str::to_owned)
    }
    fn send(&self, out: Out) {
        self.out.lock().unwrap().push(out);
        self.work.store(true, Ordering::Release);
    }
    fn say(&self, text: impl Into<String>) {
        self.send(Out::Say(text.into()));
    }
    fn debug(&self, text: impl FnOnce() -> String) {
        if self.debug.load(Ordering::Relaxed) {
            self.chat.log(&text());
        }
    }
    fn warn(&self, text: &str) {
        self.chat.log(text);
    }
    fn report(&self, text: impl Into<String>, level: Level) {
        {
            let mut state = self.state();
            let number = state.report.as_ref().map_or(0, |report| report.number) + 1;
            state.report = Some(Report { number, text: text.into(), level });
        }
        self.changed();
    }
    /// Changes the settings and saves them.
    fn edit<R>(&self, change: impl FnOnce(&mut Value) -> R) -> Result<R> {
        let mut result = None;
        self.settings.mutate(true, |data| {
            result = Some(change(data));
            Ok(())
        })?;
        self.changed();
        result.context("Settings were not changed")
    }
    /// Tells the windows, once for everything that happens within a moment.
    fn changed(&self) {
        let windows = self.stage.windows();
        if !windows.bar && !windows.manager {
            return;
        }
        let mut state = self.state();
        if state.push_at.is_some() {
            return;
        }
        state.push_at = Some((self.clock)() + 120);
        drop(state);
        let this = self.this.clone();
        let timer = self.runtime.clone().timer(&self.owner, 120, None, move |_, dispatch, _| {
            this.upgrade().map_or(Ok(()), |this| this.step(dispatch))
        });
        if let Err(error) = timer {
            self.runtime.record_error(format!("Preset Switch: {error:#}"));
        }
    }

    // What the character has on.
    fn worn(&self) -> BTreeMap<u32, Worn> {
        let items = self.model.inventory.items(Container::Equipment).unwrap_or_default();
        let read = |item: &toolbox_plugin::game_model::Item| {
            let item = item.lock().unwrap();
            let fields = &item.fields;
            let name = item.data.as_ref().and_then(client_name);
            let slot = fields.get("slot")?.as_u64()? as u32;
            let crystals = fields.get("crystals").and_then(Value::as_array).into_iter().flatten();
            Some((slot, Worn {
                id: fields.get("id").and_then(int).unwrap_or(0),
                item: wire::Item {
                    slot,
                    dbid: fields.get("dbid")?.as_u64()?,
                    set: fields.get("passivitySet").and_then(int).unwrap_or(0) as u32,
                    crystals: crystals.filter_map(int).filter(|id| *id != 0).map(|id| id as u32).collect(),
                },
                name,
            }))
        };
        items.iter().filter_map(read).collect()
    }
    /// The saved slots that hold something else right now.
    fn differing(worn: &BTreeMap<u32, Worn>, saved: &BTreeMap<u32, Value>) -> Vec<u32> {
        let same = |slot: &u32, item: &Value| {
            worn.get(slot).is_some_and(|worn| item["dbid"] == worn.item.dbid.to_string())
        };
        saved.iter().filter(|(slot, item)| !same(slot, item)).map(|(slot, _)| *slot).collect()
    }
    fn is_out(&self, dbid: &Value) -> bool {
        self.state().servants.values().any(|servant| *dbid == servant.dbid)
    }
    fn crests_on(&self) -> Option<Vec<i64>> {
        let state = self.state();
        Some(state.crests.as_ref()?.iter().filter(|(_, on)| **on).map(|(id, _)| *id).collect())
    }

    // Packets learned from the game.
    fn page_packet(&self, page: i64) -> Option<Vec<u8>> {
        let data = self.data();
        let learned = &data["learned"];
        let known = &learned["epPages"][page.to_string()];
        if !known.is_null() {
            return self.wire.learned(wire::TALENTS, known);
        }
        let template = &learned["epTemplate"];
        let delta = int(&template["delta"])?;
        let body = ((page + delta) as u32).to_le_bytes();
        self.wire.learned(wire::TALENTS, &json!({"off":template["off"],"hex":wire::hex(&body)}))
    }
    fn polish_packet(&self, group: i64, option: i64) -> Option<Vec<u8>> {
        let data = self.data();
        let learned = &data["learned"];
        let known = &learned["polish"][option.to_string()];
        if !known.is_null() {
            return self.wire.learned(wire::POLISH, known);
        }
        // Another option's packet, with this one's numbers in it.
        let template = &learned["polishTemplate"];
        let mut body = wire::unhex(template)?;
        let mut put = |at: usize, number: i64| -> Option<()> {
            body.get_mut(at..at + 4)?.copy_from_slice(&(number as u32).to_le_bytes());
            Some(())
        };
        put(template["idOff"].as_u64()? as usize, option)?;
        if let Some(at) = template["groupOff"].as_u64() {
            put(at as usize, group)?;
        }
        self.wire.learned(wire::POLISH, &json!({"off":template["off"],"hex":wire::hex(&body)}))
    }
    fn polish_list_packet(&self) -> Option<Vec<u8>> {
        self.wire.learned(wire::POLISH_LIST, &self.data()["learned"]["polishListRequest"])
    }
    fn learn(&self, change: impl FnOnce(&mut Value)) {
        if let Err(error) = self.edit(|data| change(&mut data["learned"])) {
            self.runtime.record_error(format!("Preset Switch: {error:#}"));
        }
    }
    fn learn_page(&self, packet: Value, page: i64) {
        self.debug(|| format!("learned C_LOAD_EP_PAGE for page {page}: {}", packet["hex"]));
        self.learn(|learned| {
            if let Some(Ok(body)) = wire::unhex(&packet).map(<[u8; 4]>::try_from) {
                learned["epTemplate"] = json!({"off":packet["off"],"hex":packet["hex"],"delta":i64::from(u32::from_le_bytes(body)) - page});
            }
            learned["epPages"][page.to_string()] = packet;
        });
    }
    fn learn_option(&self, packet: &Value, option: i64, found: Option<&Found>) {
        self.debug(|| format!("learned C_RQ_SKILL_POLISHING_CHANGE_OPTION for option {option}: {}", packet["hex"]));
        self.learn(|learned| {
            learned["polish"][option.to_string()] = json!({"off":packet["off"],"hex":packet["hex"]});
            if let Some(found) = found {
                learned["polishTemplate"] = json!({"off":packet["off"],"hex":packet["hex"],"idOff":found.at,
                    "groupOff":found.group_at.map_or(-1, |at| at as i64),"group":found.group});
            }
        });
    }
    /// Forgets the option the player chose last.
    fn take_chosen(&self) -> Option<Chosen> {
        let chosen = self.state().chosen_option.take()?;
        self.runtime.clone().cancel_timer(chosen.timer);
        Some(chosen)
    }
}
fn client_name(data: &client_data::Attributes) -> Option<String> {
    data.lock().unwrap().get("name")?.as_str().filter(|name| !name.is_empty()).map(str::to_owned)
}

/// A known skill option in the contents of a packet.
struct Found {
    option: i64,
    at: usize,
    group: i64,
    group_at: Option<usize>,
}
fn find_option(groups: &HashMap<i64, i64>, body: &[u8]) -> Option<Found> {
    let numbers = || (0..body.len().saturating_sub(3)).filter_map(|at| Some((at, i64::from(wire::u32_at(body, at)?))));
    let (at, option) = numbers().find(|(_, number)| *number != 0 && groups.contains_key(number))?;
    let group = groups[&option];
    let group_at = numbers().find(|(place, number)| *number == group && place.abs_diff(at) >= 4).map(|(at, _)| at);
    Some(Found { option, at, group, group_at })
}

/// After everything else, whatever others did with the packet.
fn after() -> HookOptions {
    HookOptions {
        order: 100.,
        filter: HookFilter { fake: None, incoming: None, modified: None, silenced: None },
        once: false,
    }
}
fn from_client() -> HookOptions {
    HookOptions {
        order: -100.,
        filter: HookFilter { fake: Some(false), incoming: Some(false), modified: None, silenced: None },
        once: false,
    }
}

struct Hooks<'a> {
    this: &'a Arc<Mod>,
    runtime: &'a mut Runtime,
    dispatch: &'a mut Dispatch,
}
impl Hooks<'_> {
    /// A game version without this packet loses only that part of the mod.
    fn check(&mut self, name: &str, result: Result<u64>) {
        if result.is_err() {
            self.this.warn(&self.this.fill("Не удалось подписаться на {hook} — эта часть мода работать не будет.", &[("hook", &name)]));
        }
    }
    fn event(&mut self, name: &str, version: u32, act: impl Fn(&Arc<Mod>, &Fields) + Send + Sync + 'static) {
        let this = self.this.clone();
        let hook = self.runtime.hook_parsed_readonly(&this.owner.clone(), self.dispatch, name, version, after(), move |_, event, _, _| {
            act(&this, event);
            None
        });
        self.check(&format!("{name}.{version}"), hook);
    }
    fn raw(&mut self, name: &'static str, options: HookOptions, act: impl Fn(&Arc<Mod>, usize, &[u8]) + Send + Sync + 'static) {
        let (this, start) = (self.this.clone(), wire::start(self.dispatch, name));
        let hook = self.runtime.hook_raw(&this.owner.clone(), self.dispatch, name, options, move |_, _, data, _, _, _| {
            if data.len() >= start {
                act(&this, start, data);
            }
            RawHookOutcome::Pass
        });
        self.check(&format!("{name}.raw"), hook);
    }
    fn on(&mut self, name: &str, act: impl Fn(&Arc<Mod>) + Send + Sync + 'static) -> Result<()> {
        let this = self.this.clone();
        self.runtime.on(&this.owner.clone(), name, false, move |_, _, _| {
            act(&this);
            Ok(())
        })?;
        Ok(())
    }
}

fn glyph_hooks(hooks: &mut Hooks) {
    hooks.event("S_CREST_INFO", 2, |this, event| {
        this.state().crests = Some(list(event, "crests").map(|crest| (field(crest, "id"), is_on(crest, "enable"))).collect());
        this.answer(|reply| *reply == Reply::Glyphs);
        this.changed();
    });
    hooks.event("S_CREST_APPLY", 2, |this, event| {
        if let Some(crests) = &mut this.state().crests {
            crests.insert(field(event, "id"), is_on(event, "enable"));
        }
        this.changed();
    });
    hooks.event("S_CREST_CHANGE_FAIL", 1, |this, _| {
        let busy = {
            let mut state = this.state();
            state.crests_refused = true;
            state.busy.is_some()
        };
        this.answer(|reply| *reply == Reply::Glyphs);
        if !busy {
            let text = this.text("Набор символов не сменился: открыто другое окно взаимодействия (NPC, банк, торговля, крафт…). Закройте его и повторите.");
            this.say(text.clone());
            this.report(text, Level::Warning);
        }
    });
}
fn gear_hooks(hooks: &mut Hooks) {
    // Only for debugging: does the game build this packet the way the mod does?
    hooks.raw(wire::EQUIP, from_client(), |this, start, data| {
        let Some((me, items)) = wire::read_equip(start, data) else {
            return this.debug(|| "C_CHANGE_EQUIP_PRESET parse error".into());
        };
        let same = this.wire.equip(me, &items).is_some_and(|ours| ours[start..] == data[start..]);
        let hex = wire::hex(data);
        this.debug(|| {
            let crystals: usize = items.iter().map(|item| item.crystals.len()).sum();
            let same = if same { "the same as" } else { "DIFFERENT from" };
            format!("C_CHANGE_EQUIP_PRESET (client): {} items, {crystals} crystals, {same} the mod's: {hex}", items.len())
        });
        if !same {
            this.warn(&this.fill("C_CHANGE_EQUIP_PRESET от клиента не совпал со сборкой мода: {hex}", &[("hex", &hex)]));
        }
    });
}
fn servant_hooks(hooks: &mut Hooks) {
    hooks.event("S_REQUEST_SPAWN_SERVANT", 4, |this, event| {
        let number = |key: &str| event.get(key).and_then(FieldValue::as_u64).unwrap_or(0);
        if !this.model.me.is(number("ownerId")) {
            return;
        }
        let name = match event.get("name") {
            Some(FieldValue::String(name)) => name.clone(),
            _ => String::new(),
        };
        let dbid = number("dbid").to_string();
        let servant = Servant { id: field(event, "id"), dbid: dbid.clone(), kind: field(event, "type"), name };
        this.state().servants.insert(number("gameId"), servant);
        this.answer(|reply| matches!(reply, Reply::Servant(wanted) if *wanted == dbid));
        this.changed();
    });
    hooks.event("S_REQUEST_DESPAWN_SERVANT", 1, |this, event| {
        let id = event.get("gameId").and_then(FieldValue::as_u64).unwrap_or(0);
        if this.state().servants.shift_remove(&id).is_some() {
            this.changed();
        }
    });
    hooks.raw(wire::SERVANT, from_client(), |this, start, data| {
        let at = |at: usize| wire::u32_at(data, start + at);
        if let (Some(counter), Some(id), Some(dbid), Some(_)) = (at(0), at(8), at(12), at(16)) {
            this.state().servant_counter = counter as i32;
            this.debug(|| format!("C_REQUEST_SPAWN_SERVANT (client): counter {counter}, servant {id}, dbid {dbid}"));
        }
    });
}
fn card_hooks(hooks: &mut Hooks) {
    hooks.raw("S_CARD_DATA", after(), |this, start, data| {
        // The last number is the preset. Other players' cards come the same way.
        let (Some(id), Some(preset)) = (wire::u64_at(data, start + 14), wire::u32_at(data, start + 26)) else { return };
        if this.model.me.is(id) {
            this.state().card_preset = Some(preset.into());
            this.changed();
        }
    });
    hooks.raw("S_CHANGE_CARD_PRESET", after(), |this, start, data| {
        let Some(preset) = wire::u32_at(data, start) else { return };
        this.state().card_preset = Some(preset.into());
        this.answer(|reply| *reply == Reply::Cards(preset.into()));
        this.changed();
    });
}
fn talent_hooks(hooks: &mut Hooks) {
    let major = hooks.dispatch.major_patch_version();
    let version = if major >= 105 { 3 } else if major >= 96 { 2 } else { 1 };
    hooks.event("S_LOAD_EP_INFO", version, |this, event| {
        if event.contains_key("activePreset") {
            this.state().page = Some(field(event, "activePreset"));
        }
        this.changed();
    });
    if major < 96 {
        return;
    }
    hooks.event("TTB_S_LOAD_EP_PAGE", 1, |this, event| {
        let page = field(event, "activePreset");
        let chosen = {
            let mut state = this.state();
            state.page = Some(page);
            state.chosen_page.take()
        };
        if let Some(packet) = chosen {
            this.learn_page(packet, page);
        }
        this.answer(|reply| *reply == Reply::Page);
        this.changed();
    });
    hooks.raw(wire::TALENTS, from_client(), |this, start, data| {
        let packet = wire::learn(start, data);
        this.debug(|| format!("C_LOAD_EP_PAGE (client): {}", packet["hex"]));
        this.state().chosen_page = Some(packet);
    });
}
fn polish_hooks(hooks: &mut Hooks) {
    hooks.event("S_RP_SKILL_POLISHING_LIST", 1, |this, event| {
        let mut polish = IndexMap::new();
        let mut groups = HashMap::new();
        for option in list(event, "optionEffects") {
            let (id, group) = (field(option, "id"), field(option, "group"));
            groups.insert(id, group);
            let on = polish.entry(group).or_insert(0);
            if is_on(option, "active") {
                *on = id;
            }
        }
        let (before, unknown) = {
            let mut state = this.state();
            state.polish_groups = groups;
            let unknown = state.chosen_option.as_ref().is_some_and(|chosen| chosen.option.is_none());
            (state.polish.replace(polish.clone()).filter(|before| !before.is_empty()), unknown)
        };
        this.answer(|reply| *reply == Reply::PolishList);
        this.changed();
        // What the player just chose is what is different now.
        if let (Some(before), true) = (before, unknown) {
            let new = polish.iter().find(|(group, id)| **id != 0 && before.get(*group) != Some(*id));
            if let (Some(chosen), Some((_, option))) = (this.take_chosen(), new) {
                this.learn_option(&chosen.packet, *option, None);
            }
        }
    });
    hooks.raw(wire::POLISH_LIST, from_client(), |this, start, data| {
        let packet = wire::learn(start, data);
        if this.data()["learned"]["polishListRequest"] != packet {
            this.learn(|learned| learned["polishListRequest"] = packet);
        }
    });
    hooks.raw(wire::POLISH, from_client(), |this, start, data| {
        let packet = wire::learn(start, data);
        let found = find_option(&this.state().polish_groups, &data[start..]);
        this.debug(|| {
            let found = found.as_ref().map(|found| format!(" -> option {}, group {}", found.option, found.group));
            format!("C_RQ_SKILL_POLISHING_CHANGE_OPTION (client): {}{}", packet["hex"], found.unwrap_or_default())
        });
        this.take_chosen();
        if let Some(found) = &found {
            this.learn_option(&packet, found.option, Some(found));
        }
        let me = Arc::downgrade(this);
        let timer = this.runtime.clone().timer(&this.owner, 5000, None, move |_, _, _| {
            if let Some(this) = me.upgrade() {
                this.state().chosen_option = None;
            }
            Ok(())
        });
        if let Ok(timer) = timer {
            this.state().chosen_option = Some(Chosen { packet, option: found.map(|found| found.option), timer });
        }
    });
    hooks.raw("S_RP_SKILL_POLISHING_CHANGE_OPTION", after(), |this, start, data| {
        let body = &data[start..];
        this.debug(|| format!("S_RP_SKILL_POLISHING_CHANGE_OPTION: {}", wire::hex(body)));
        this.answer(|reply| *reply == Reply::Polish);
        let (chosen, told) = {
            let state = this.state();
            let Some(chosen) = state.chosen_option.as_ref().filter(|_| state.busy.is_none()) else { return };
            ((chosen.packet.clone(), chosen.option), find_option(&state.polish_groups, body).map(|found| found.option))
        };
        if let (None, Some(option)) = (chosen.1, told) {
            this.learn_option(&chosen.0, option, None);
        }
        let known = {
            let mut state = this.state();
            let option = told.or(chosen.1).and_then(|option| Some((*state.polish_groups.get(&option)?, option)));
            if let (Some((group, option)), Some(polish)) = (option, &mut state.polish) {
                polish.insert(group, option);
            }
            option.is_some()
        };
        if known {
            this.take_chosen();
            this.changed();
        } else if let Some(packet) = this.polish_list_packet() {
            // The new list will show what changed.
            this.send(Out::Packet(packet));
        }
    });
}

pub fn install(
    root: &Path,
    runtime: &mut Runtime,
    owner: &Owner,
    dispatch: &mut Dispatch,
    chat: Arc<Chat>,
    clock: Millis,
    services: &Services,
) -> Result<Port> {
    let model = services.model.clone().context("Preset Switch requires native game state")?;
    model.initialize(dispatch, "contract")?;
    model.initialize(dispatch, "inventory")?;
    let settings = services.settings.get(ID)?;
    let game = services.client.as_ref().map_or(0, |client| client.game_pid);
    let client = match &services.client {
        Some(client) => {
            let wake = client.queries.bind_waker(owner, services.wake.clone())?;
            Some((client.queries.clone(), client.client_id, wake))
        }
        None => None,
    };
    let stage = Stage::new(services.settings.open_desk(ID, game.into()), services.settings.clone());
    let this = Arc::new_cyclic(|this| Mod {
        this: this.clone(),
        state: Mutex::default(),
        tasks: Mutex::default(),
        out: Mutex::default(),
        work: AtomicBool::new(false),
        asking: AtomicUsize::new(0),
        debug: Arc::default(),
        sniffer: Mutex::default(),
        stage,
        settings: settings.clone(),
        bank: services.settings.clone(),
        chat,
        prefix: services.label(ID, "Preset Switch"),
        owner: owner.clone(),
        runtime: runtime.clone(),
        model,
        client,
        wire: Wire::new(dispatch),
        clock,
        folder: root.join("modules").join(ID),
    });
    let me = this.model.me.snapshot();
    *this.stage.player.lock().unwrap() = (me["gameId"].is_u64(), this.me());
    this.stage.publish();
    {
        let mut stages = STAGES.lock().unwrap();
        stages.retain(|stage| stage.strong_count() > 0);
        stages.push(Arc::downgrade(&this.stage));
    }

    let mut hooks = Hooks { this: &this, runtime, dispatch };
    glyph_hooks(&mut hooks);
    gear_hooks(&mut hooks);
    servant_hooks(&mut hooks);
    card_hooks(&mut hooks);
    talent_hooks(&mut hooks);
    polish_hooks(&mut hooks);
    // Which buttons can be pressed depends on these.
    for name in ["me.enter_combat", "me.leave_combat", "me.die", "me.resurrect", "contract.begin", "contract.end"] {
        hooks.on(&format!("game.{name}"), |this| this.changed())?;
    }
    hooks.on("game.inventory.update", |this| {
        let worn = std::cell::LazyCell::new(|| this.worn());
        this.answer(|reply| matches!(reply, Reply::Worn(wanted) if Mod::differing(&worn, wanted).is_empty()));
        this.changed();
    })?;
    hooks.on("game.enter_game", |this| this.entered())?;
    hooks.on("game.leave_game", |this| this.left())?;
    hooks.on("game.leave_loading_screen", |this| {
        if std::mem::take(&mut this.state().summon_on_load) {
            this.summon();
        }
    })?;
    commands::register(&this, runtime)?;

    let (poll, closing, saving, restoring) = (this.clone(), this.clone(), this.clone(), this);
    Ok(Port {
        settings: Some(settings),
        cleanup: Some(Arc::new(move || {
            closing.tasks.lock().unwrap().clear();
            closing.stage.leave();
        })),
        poll: Some(Arc::new(move |dispatch| poll.step(dispatch))),
        save_state: Some(Arc::new(move || saving.save_state())),
        restore_state: Some(Arc::new(move |saved| restoring.restore_state(&saved))),
        ..Port::new(owner)
    })
}
impl Mod {
    /// The windows of all connections of this Toolbox.
    fn all_stages(&self) -> Vec<Arc<Stage>> {
        let stages = STAGES.lock().unwrap();
        stages.iter().filter_map(Weak::upgrade).filter(|stage| stage.belongs_to(&self.bank)).collect()
    }
    fn entered(self: &Arc<Self>) {
        let me = self.me();
        // Changing the channel can be a new connection. It takes the windows over from the old one, but
        // not from another game with another character.
        let (mut bar, mut manager) = (false, false);
        for other in self.all_stages() {
            let player = other.player.lock().unwrap().clone();
            if Arc::ptr_eq(&other, &self.stage) || player.0 && player.1.is_some() && player.1 != me {
                continue;
            }
            let windows = other.windows();
            bar |= windows.bar;
            manager |= other.is_manager_seen();
            other.close();
            self.chat.log(&format!("took over windows from a previous connection ({})", player.1.as_deref().unwrap_or("?")));
        }
        let first = {
            let mut state = self.state();
            state.summon_on_load = true;
            !std::mem::replace(&mut state.opened, true)
        };
        *self.stage.player.lock().unwrap() = (true, me);
        self.stage.change_windows(|_| {});
        self.set_hotkeys();
        self.changed();
        if bar {
            self.open_bar();
        }
        if manager {
            self.open_manager();
        }
        if first && !bar && !manager {
            let this = self.clone();
            self.start(async move {
                this.sleep(1000).await;
                let data = this.data();
                if options::on(&data, "gui.barOnLogin") {
                    this.open_bar();
                }
                if options::on(&data, "gui.managerOnLogin") {
                    this.open_manager();
                }
            });
        }
    }
    fn left(&self) {
        // Nothing goes on without the character.
        self.tasks.lock().unwrap().clear();
        self.take_chosen();
        {
            let mut state = self.state();
            let old = std::mem::take(&mut *state);
            *state = State { opened: old.opened, report: old.report, names: old.names, logged_report: old.logged_report, ..State::default() };
        }
        self.stage.player.lock().unwrap().0 = false;
        self.stage.change_windows(|_| {});
        if let Some(hotkeys) = &*self.stage.hotkeys.lock().unwrap() {
            hotkeys.set(&[]);
        }
        self.changed();
    }
    fn save_state(&self) -> Value {
        let state = self.state();
        json!({"crests":state.crests,"page":state.page,"polish":state.polish,"groups":state.polish_groups,"opened":state.opened})
    }
    fn restore_state(&self, saved: &Value) {
        fn read<T: serde::de::DeserializeOwned>(value: &Value) -> Option<T> {
            serde_json::from_value(value.clone()).ok()
        }
        let mut state = self.state();
        state.crests = read(&saved["crests"]);
        state.page = saved["page"].as_i64();
        state.polish = read(&saved["polish"]);
        state.polish_groups = read(&saved["groups"]).unwrap_or_default();
        state.opened = saved["opened"] == true;
    }
}
