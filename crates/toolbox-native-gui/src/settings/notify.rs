//! Battle Notify's page: its alerts by class, in words instead of files full of numbers.
use super::*;
use serde_json::json;
use toolbox_native::battle::{
    config::{self, Edit},
    notify,
    state::{CLASSES, ENRAGE},
};

pub(super) const SEARCH: &str = "bn.search";
const MESSAGE: &str = "bn.message";
const SECONDS: &str = "bn.seconds";
const REPEAT: &str = "bn.repeat";
const STACKS: &str = "bn.stacks";
const COLOR: &str = "bn.color";
const STYLE_COLOR: &str = "bn.style.color";
pub(super) const BOXES: [&str; 7] = [SEARCH, MESSAGE, SECONDS, REPEAT, STACKS, COLOR, STYLE_COLOR];
/// What the mod does if nothing is saved.
const NO_STYLE: &str = "{chat}{alert}{red}";
const PLACES: [(&str, &str); 3] =
    [("alert", "Middle of the Screen"), ("notice", "Middle, with a Sound"), ("chat", "Chat")];
const COLORS: [&str; 10] =
    ["white", "red", "orange", "yellow", "green", "lightblue", "blue", "darkblue", "violet", "grey"];
/// The blanks of a message: as saved, as shown, and as its button says.
const BLANKS: [(&str, &str, &str); 5] = [
    ("{icon}", "{icon}", "Icon"),
    ("{duration}", "{time left}", "Time Left"),
    ("{name}", "{name}", "Name"),
    ("{stacks}", "{stacks}", "Stacks"),
    ("{nextEnrage}", "{next enrage}", "Next Enrage %"),
];

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Starts,
    Stacks,
    Ending,
    Ends,
    Missing,
    AlmostReady,
    Ready,
    Reset,
}
impl Kind {
    const BUFF: [Self; 5] = [Self::Starts, Self::Stacks, Self::Ending, Self::Ends, Self::Missing];
    const COOLDOWN: [Self; 3] = [Self::AlmostReady, Self::Ready, Self::Reset];

    /// Its name on the page, and what it means.
    fn words(self) -> (&'static str, &'static str) {
        match self {
            Self::Starts => ("When It Starts", "The moment it appears."),
            Self::Stacks => ("When It Stacks Up", "Once there are enough stacks."),
            Self::Ending => ("Before It Runs Out", "So you can use it again in time."),
            Self::Ends => ("When It's Gone", "It ran out or was removed."),
            Self::Missing => ("While It's Missing", "Reminds you until it is back."),
            Self::AlmostReady => ("Just Before It's Ready", "A few seconds early, so you can prepare."),
            Self::Ready => ("When It's Ready", "Reminds you until you use it."),
            Self::Reset => ("When It Gets Reset", "A glyph made it ready early."),
        }
    }
    /// The messages to choose from. "@" is the name of the buff, skill or item.
    fn messages(self) -> [&'static str; 3] {
        match self {
            Self::Starts => ["{icon} {duration}", "@!", "{icon} @ {duration}"],
            Self::Stacks => ["{icon} {stacks}", "@ {stacks}", "{icon} @ {stacks}"],
            Self::Ending => ["{icon} {duration}", "@ ends in {duration}", "{icon} @ {duration}"],
            Self::Ends => ["{icon} Ended", "@ ended", "{icon} @ ended"],
            Self::Missing => ["Missing {icon}", "Missing @", "{icon} Missing @"],
            Self::AlmostReady => ["{icon} {duration}", "@ ready in {duration}", "{icon} @ {duration}"],
            Self::Ready => ["{icon} Ready", "@ is ready", "{icon} @ is ready"],
            Self::Reset => ["{icon} Reset", "@ reset", "{icon} @ reset"],
        }
    }
    /// It is shown again and again.
    fn repeats(self) -> bool {
        matches!(self, Self::Missing | Self::Ready)
    }
    fn counts_down(self) -> bool {
        matches!(self, Self::Ending | Self::AlmostReady)
    }
}
#[derive(Clone, Copy, Debug, PartialEq)]
enum When {
    Always,
    Combat,
    Enrage,
}
/// The mod reads the type without looking at capitals.
fn kind(alert: &Value) -> (Kind, When) {
    let name = alert["type"].as_str().unwrap_or("").to_lowercase();
    // "During enrage" of an ending cooldown has always meant "in combat" to the mod.
    let (name, when) = if let Some(name) = name.strip_suffix("duringcombat") {
        (name, When::Combat)
    } else if let Some(name) = name.strip_suffix("duringenrage") {
        (name, if name == "ready" { When::Enrage } else { When::Combat })
    } else {
        (name.as_str(), When::Always)
    };
    let kind = match name {
        "refreshed" | "addedorrefreshed" => Kind::Stacks,
        "expiring" if is_buff(alert) => Kind::Ending,
        "expiring" => Kind::AlmostReady,
        "removed" => Kind::Ends,
        "missing" => Kind::Missing,
        "ready" => Kind::Ready,
        "reset" => Kind::Reset,
        _ => Kind::Starts,
    };
    (kind, when)
}
fn type_name(kind: Kind, when: When) -> &'static str {
    match (kind, when) {
        (Kind::Starts, _) => "Added",
        (Kind::Stacks, _) => "AddedOrRefreshed",
        (Kind::Ends, _) => "Removed",
        (Kind::Missing, When::Combat) => "MissingDuringCombat",
        (Kind::Missing, _) => "Missing",
        (Kind::AlmostReady, When::Combat) => "ExpiringDuringCombat",
        (Kind::Ending | Kind::AlmostReady, _) => "Expiring",
        (Kind::Ready, When::Always) => "Ready",
        (Kind::Ready, When::Combat) => "ReadyDuringCombat",
        (Kind::Ready, When::Enrage) => "ReadyDuringEnrage",
        (Kind::Reset, _) => "Reset",
    }
}
/// When this alert can fire. Only one choice means there is nothing to choose.
fn whens(kind: Kind) -> &'static [(When, &'static str)] {
    match kind {
        Kind::Missing | Kind::AlmostReady => &[(When::Combat, "Only in Combat"), (When::Always, "All the Time")],
        Kind::Ready => {
            &[(When::Combat, "Only in Combat"), (When::Always, "All the Time"), (When::Enrage, "Only While the Boss Is Enraged")]
        }
        _ => &[],
    }
}
const TARGETS: [(&str, &str); 4] =
    [("Self", "Me"), ("MyBoss", "My Boss"), ("Party", "Someone in My Party"), ("PartyIncludingSelf", "Me or My Party")];
/// The place in `TARGETS`.
fn target(alert: &Value) -> usize {
    let name = alert["target"].as_str().unwrap_or("");
    TARGETS.iter().position(|(saved, _)| saved.eq_ignore_ascii_case(name)).unwrap_or(0)
}
fn is_buff(alert: &Value) -> bool {
    toolbox_native::settings::truthy(&alert["abnormalities"])
}
/// A number or a list of numbers.
fn numbers(value: &Value) -> Vec<u32> {
    toolbox_native::battle::events::list(Some(value))
        .iter()
        .filter_map(|value| value.as_u64().or_else(|| value.as_str()?.parse().ok())?.try_into().ok())
        .collect()
}
fn number(alert: &Value, key: &str, otherwise: u32) -> u32 {
    numbers(&alert[key]).first().copied().filter(|number| *number > 0).unwrap_or(otherwise)
}
fn seconds(alert: &Value) -> Vec<u32> {
    let saved = numbers(&alert["time_remaining"]);
    if saved.is_empty() || saved == [0] { vec![6] } else { saved }
}
fn joined(numbers: &[u32]) -> String {
    numbers.iter().map(u32::to_string).collect::<Vec<_>>().join(", ")
}

/// A message without the marks that say where and in which color it is shown.
#[derive(Clone, Debug, PartialEq)]
struct Look {
    places: [bool; 3],
    /// A name from `COLORS`, or "#" and six digits.
    color: Option<String>,
    text: String,
}
fn color(tag: &str) -> Option<String> {
    let tag = tag.trim_matches(['{', '}']).to_lowercase();
    let is_hex = tag.len() == 7 && tag.starts_with('#') && tag[1..].bytes().all(|byte| byte.is_ascii_hexdigit());
    let tag = if tag == "gray" { "grey".into() } else { tag };
    (is_hex || notify::known(&tag).is_some()).then_some(tag)
}
fn color_value(name: &str) -> u32 {
    let hex = notify::known(name).unwrap_or(name);
    u32::from_str_radix(hex.trim_start_matches('#'), 16).unwrap_or(0xffffff)
}
impl Look {
    fn read(message: &str) -> Self {
        let mut look = Self { places: [false; 3], color: None, text: message.to_owned() };
        for tag in notify::tags(message) {
            let name = tag.trim_matches(['{', '}']).to_lowercase();
            if let Some(place) = PLACES.iter().position(|(saved, _)| *saved == name) {
                look.places[place] = true;
                look.text = look.text.replacen(&tag, "", 1);
            }
        }
        let first = notify::tags(&look.text).into_iter().next();
        if let Some(tag) = first.filter(|tag| look.text.trim_start().starts_with(tag.as_str())) {
            if let Some(found) = color(&tag) {
                look.color = Some(found);
                look.text = look.text.replacen(&tag, "", 1);
            }
        }
        look.text = look.text.trim().to_owned();
        look
    }
    fn write(&self) -> String {
        let mut message = String::new();
        for ((name, _), on) in PLACES.iter().zip(self.places) {
            if on {
                message += &format!("{{{name}}}");
            }
        }
        if let Some(color) = &self.color {
            message += &format!("{{{color}}}");
        }
        message + &self.text
    }
}
fn style(data: &Value) -> Look {
    let saved = data[config::STYLE].as_str().filter(|style| !style.is_empty());
    Look::read(saved.unwrap_or(NO_STYLE))
}
fn to_shown(text: &str) -> String {
    BLANKS.iter().fold(text.to_owned(), |text, (saved, shown, _)| text.replace(saved, shown))
}
fn to_saved(text: &str) -> String {
    BLANKS.iter().fold(text.to_owned(), |text, (saved, shown, _)| text.replace(shown, saved))
}
/// The blanks that say something in this alert.
fn blanks(alert: &Value) -> Vec<(&'static str, &'static str)> {
    let kind = kind(alert).0;
    let who = target(alert);
    BLANKS
        .iter()
        .filter(|(saved, ..)| match *saved {
            "{icon}" => true,
            "{duration}" => matches!(kind, Kind::Starts | Kind::Stacks | Kind::Ending | Kind::AlmostReady),
            "{name}" => is_buff(alert),
            "{stacks}" => is_buff(alert) && !matches!(kind, Kind::Missing | Kind::Ends),
            _ => is_buff(alert) && who == 1,
        })
        .map(|(saved, _, label)| (*saved, *label))
        .collect()
}

#[derive(Clone, Debug, PartialEq)]
enum Piece {
    Text(String, u32),
    Icon,
}
/// The message as the game shows it, with sample values.
fn pieces(alert: &Value, style: &Look) -> Vec<Piece> {
    let look = Look::read(alert["message"].as_str().unwrap_or(""));
    let time = if kind(alert).0.counts_down() { seconds(alert)[0] } else { 20 };
    let name = if target(alert) == 1 { "Boss" } else { "Player" };
    // The style may have words of its own.
    let text = format!("{} {}", style.text, look.text)
        .replacen("{duration}", &format!("{time}s"), 1)
        .replacen("{stacks}", &(number(alert, "required_stacks", 1) + 1).to_string(), 1)
        .replacen("{name}", name, 1)
        .replacen("{nextEnrage}", "55%", 1);
    let mut now = color_value(look.color.as_ref().or(style.color.as_ref()).map_or("white", String::as_str));
    let mut pieces = Vec::new();
    let mut rest = text.trim();
    for tag in notify::tags(rest) {
        let Some((before, after)) = rest.split_once(&tag) else { continue };
        if !before.is_empty() {
            pieces.push(Piece::Text(before.into(), now));
        }
        if tag == "{icon}" {
            pieces.push(Piece::Icon);
        } else if let Some(color) = color(&tag) {
            now = color_value(&color);
        }
        rest = after;
    }
    if !rest.is_empty() {
        pieces.push(Piece::Text(rest.into(), now));
    }
    pieces
}

/// The names behind the numbers. They come with Shinra Meter.
#[derive(Default)]
struct Book {
    #[cfg(feature = "shinra-preview")]
    names: crate::meter_events_names::Names,
}
/// A buff, skill or item to choose, or one that was chosen.
#[derive(Clone, Debug, PartialEq)]
struct Thing {
    name: String,
    about: String,
    icon: String,
    ids: Vec<u32>,
}
#[derive(Clone, Copy, Debug, PartialEq)]
enum Sort {
    Buff,
    Skill,
    Item,
}
impl Sort {
    fn field(self) -> &'static str {
        match self {
            Self::Buff => "abnormalities",
            Self::Skill => "skills",
            Self::Item => "items",
        }
    }
}
impl Book {
    fn name(&self, _class: &str, sort: Sort, id: u32) -> (String, String) {
        if sort == Sort::Buff && id == ENRAGE {
            return ("Enrage".into(), String::new());
        }
        #[cfg(feature = "shinra-preview")]
        match sort {
            Sort::Buff => return (self.names.buff_name(id), self.names.buff_icon(id).to_owned()),
            Sort::Skill => {
                if let Some(family) = self.names.family(&title(_class), id) {
                    return (family.name.clone(), family.icon.clone());
                }
            }
            Sort::Item => {}
        }
        (format!("{sort:?} {id}"), String::new())
    }
    /// The numbers of one kind in an alert, with the ones that share a name taken together.
    fn chosen(&self, class: &str, alert: &Value, sort: Sort) -> Vec<Thing> {
        let mut chosen: Vec<Thing> = Vec::new();
        for id in numbers(&alert[sort.field()]) {
            let (name, icon) = self.name(class, sort, id);
            match chosen.iter_mut().find(|thing| thing.name == name) {
                Some(thing) => thing.ids.push(id),
                None => chosen.push(Thing { name, about: String::new(), icon, ids: vec![id] }),
            }
        }
        chosen
    }
    fn all_chosen(&self, class: &str, alert: &Value) -> Vec<(Sort, Thing)> {
        let sorts: &[Sort] = if is_buff(alert) { &[Sort::Buff] } else { &[Sort::Skill, Sort::Item] };
        sorts.iter().flat_map(|&sort| self.chosen(class, alert, sort).into_iter().map(move |thing| (sort, thing))).collect()
    }
    fn find(&self, class: &str, sort: Sort, text: &str) -> Vec<Thing> {
        let text = text.trim();
        let mut found: Vec<Thing> = Vec::new();
        if sort == Sort::Buff && text.len() > 2 && "enraged".starts_with(&text.to_lowercase()) {
            found.push(Thing {
                name: "Enrage".into(),
                about: "The boss is enraged. The time left is a good guess.".into(),
                icon: String::new(),
                ids: vec![ENRAGE],
            });
        }
        #[cfg(feature = "shinra-preview")]
        {
            let entries = match sort {
                Sort::Buff => self.names.find_buffs(text),
                Sort::Skill => self.names.find_families(&title(class), text),
                Sort::Item => Vec::new(),
            };
            found.extend(entries.into_iter().map(|entry| Thing {
                name: entry.name,
                about: entry.about,
                icon: entry.icon,
                ids: entry.keys,
            }));
        }
        if let Some(id) = text.parse::<u32>().ok().filter(|id| *id > 0) {
            if !found.iter().any(|thing| thing.ids == [id]) {
                let (name, icon) = self.name(class, sort, id);
                found.insert(0, Thing { name, about: format!("Number {id}"), icon, ids: vec![id] });
            }
        }
        found
    }
    /// A skill's other forms never go on cooldown on their own, so they would always be "ready".
    fn fit(&self, class: &str, ids: &[u32], kind: Kind) -> Vec<u32> {
        let mut fitting: Vec<u32> = Vec::new();
        #[cfg(feature = "shinra-preview")]
        for id in ids {
            let family = self.names.family(&title(class), *id).filter(|family| family.keys.len() > 1);
            match family {
                Some(family) if kind == Kind::Ready => {
                    if !fitting.iter().any(|known| family.keys.iter().any(|key| key / 10000 == known / 10000)) {
                        fitting.push(*id);
                    }
                }
                Some(family) => {
                    for key in std::iter::once(id).chain(&family.keys) {
                        if !fitting.iter().any(|known| known / 10000 == key / 10000) {
                            fitting.push(*key);
                        }
                    }
                }
                None => fitting.push(*id),
            }
        }
        #[cfg(not(feature = "shinra-preview"))]
        {
            let _ = (class, kind);
            fitting.extend(ids);
        }
        fitting
    }
}
fn title(class: &str) -> String {
    let mut letters = class.chars();
    letters.next().map(|first| first.to_uppercase().chain(letters).collect()).unwrap_or_default()
}
/// `light` is for a light page. Without an icon there is only a mark.
fn picture(icon: &str, pixels: f32, light: bool) -> gpui::Div {
    #[cfg(feature = "shinra-preview")]
    if !icon.is_empty() {
        return crate::meter::skill_image(icon, pixels);
    }
    let _ = icon;
    div()
        .size(px(pixels))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .bg(if light { rgb(slate::inset()) } else { gpui::rgba(0xffffff1c) })
        .text_size(px(pixels * 0.55))
        .text_color(rgb(if light { slate::muted() } else { 0xf4f6f9 }))
        .child("!")
}
fn ready_messages(alert: &Value, things: &[(Sort, Thing)]) -> Vec<String> {
    let name = things.first().map_or("It", |(_, thing)| thing.name.as_str());
    kind(alert).0.messages().into_iter().map(|text| text.replace('@', name)).collect()
}
/// The whole alert in words.
fn sentence(alert: &Value, things: &[(Sort, Thing)]) -> String {
    let (kind, when) = kind(alert);
    let what = match things {
        [] => return "Not finished yet: pick what to watch".into(),
        [(_, one)] => one.name.clone(),
        [(_, one), (_, two)] => format!("{} or {}", one.name, two.name),
        [(_, one), rest @ ..] => format!("{} or {} others", one.name, rest.len()),
    };
    let who = ["you", "your boss", "someone in your party", "you or your party"][target(alert)];
    let left = || match seconds(alert).as_slice() {
        [1] => "1 second".to_owned(),
        [one] => format!("{one} seconds"),
        many => format!("{} seconds", joined(many)),
    };
    let mut text = match kind {
        Kind::Starts => format!("When {what} starts on {who}"),
        Kind::Stacks => format!("When {what} has {} or more stacks on {who}", number(alert, "required_stacks", 1) + 1),
        Kind::Ending => format!("{} before {what} runs out on {who}", left()),
        Kind::Ends => format!("When {what} is gone from {who}"),
        // Every one of them has to be missing.
        Kind::Missing if things.len() > 1 => format!("While {who} {} no {what}", if target(alert) == 0 { "have" } else { "has" }),
        Kind::Missing => format!("While {what} is missing on {who}"),
        Kind::AlmostReady => format!("{} before {what} is ready", left()),
        Kind::Ready => format!("When {what} is ready"),
        Kind::Reset => format!("When {what} gets reset"),
    };
    text += match when {
        When::Always => "",
        When::Combat => ", in combat",
        When::Enrage => ", while the boss is enraged",
    };
    text
}

pub(super) struct Page {
    /// The file whose alerts are shown.
    class: &'static str,
    /// The alert that is being changed.
    open: Option<usize>,
    search: String,
    sort: Sort,
    /// A new alert was started, and what it is about is asked first.
    making: bool,
    /// The message is typed instead of picked.
    own: bool,
    /// The extra options are shown.
    more: bool,
    removed: Option<(&'static str, usize, Value)>,
    book: Book,
    /// Why there are only numbers.
    no_names: bool,
    _reading: gpui::Task<()>,
}
impl Default for Page {
    fn default() -> Self {
        Self {
            class: config::COMMON,
            open: None,
            search: String::new(),
            sort: Sort::Buff,
            making: false,
            own: false,
            more: false,
            removed: None,
            book: Book::default(),
            no_names: false,
            _reading: gpui::Task::ready(()),
        }
    }
}
pub(super) fn is_box(module: &str, key: &str) -> bool {
    module == config::ID && BOXES.contains(&key)
}
fn whole(raw: &str, most: u32) -> Result<u32, String> {
    raw.trim()
        .trim_end_matches('s')
        .trim_end()
        .parse()
        .ok()
        .filter(|number| (1..=most).contains(number))
        .ok_or_else(|| format!("Type a whole number from 1 to {most}."))
}
fn many_seconds(raw: &str) -> Result<Vec<u32>, String> {
    let help = "Type whole seconds from 1 to 3600, like 10, 5, 3.";
    let mut all = raw
        .split([',', ' '])
        .filter(|part| !part.trim().is_empty())
        .map(|part| whole(part, 3600).map_err(|_| help.to_owned()))
        .collect::<Result<Vec<_>, _>>()?;
    all.sort_unstable_by(|a, b| b.cmp(a));
    all.dedup();
    if all.is_empty() { Err(help.into()) } else { Ok(all) }
}
fn typed_color(raw: &str) -> Result<String, String> {
    let raw = raw.trim();
    color(raw)
        .or_else(|| color(&format!("#{raw}")))
        .ok_or_else(|| "Type a color like #FF8800.".into())
}
pub(super) fn validate(key: &str, raw: &str) -> Result<(), String> {
    match key {
        SECONDS => many_seconds(raw).map(drop),
        REPEAT => whole(raw, 3600).map(drop),
        // The mod can't look for a single stack.
        STACKS if raw.trim() == "1" => Err("Type 2 or more. For the first stack, use \"When It Starts\".".into()),
        STACKS => whole(raw, 999).map(drop),
        COLOR | STYLE_COLOR => typed_color(raw).map(drop),
        _ => Ok(()),
    }
}

impl SettingsWindow {
    /// The tables are large, so they are read beside the window.
    pub(super) fn notify_names(&mut self, cx: &mut Context<Self>) {
        if self.id != config::ID {
            return;
        }
        #[cfg(feature = "shinra-preview")]
        {
            use crate::meter_events_names::Names;
            let (data, language) = {
                let c = self.controller.lock().unwrap();
                (c.meter_resources().join("data"), c.meter_preferences().map_or_else(|_| "Auto".into(), |saved| saved.language))
            };
            let read = cx.background_spawn(async move { Names::load(&data, &language) });
            self.notify._reading = cx.spawn(async move |view, cx| {
                let read = read.await;
                let _ = view.update(cx, |view, cx| {
                    match read {
                        Ok(names) => view.notify.book.names = names,
                        Err(_) => view.notify.no_names = true,
                    }
                    cx.notify();
                });
            });
        }
        #[cfg(not(feature = "shinra-preview"))]
        {
            let _ = cx;
            self.notify.no_names = true;
        }
    }
    fn notify_alert(&self) -> Option<(usize, &Value)> {
        let at = self.notify.open?;
        self.data[self.notify.class].get(at).filter(|alert| !alert.is_null()).map(|alert| (at, alert))
    }
    fn notify_save(&mut self, key: &str, label: &str, edit: Edit, cx: &mut Context<Self>) -> bool {
        let class = self.notify.class;
        let Some(data) = self.save(key, label, |c| c.edit_alert(class, edit), cx) else {
            return false;
        };
        self.data = data;
        true
    }
    fn notify_change_at(&mut self, at: usize, key: &str, change: impl FnOnce(&mut Value), cx: &mut Context<Self>) -> bool {
        let Some(old) = self.data[self.notify.class].get(at).cloned() else { return false };
        let mut new = old.clone();
        change(&mut new);
        new == old || self.notify_save(key, "Alert", Edit::Change { at, old, new }, cx)
    }
    /// Changes the open alert.
    fn notify_change(&mut self, key: &str, change: impl FnOnce(&mut Value), cx: &mut Context<Self>) -> bool {
        self.notify.open.is_some_and(|at| self.notify_change_at(at, key, change, cx))
    }
    fn notify_look(&mut self, key: &str, change: impl FnOnce(&mut Look), cx: &mut Context<Self>) -> bool {
        if key.starts_with("bn.style") {
            let mut look = style(&self.data);
            change(&mut look);
            let text = look.write();
            if Some(text.as_str()) == self.data[config::STYLE].as_str() {
                return true;
            }
            let Some(data) = self.save(key, "Look", |c| c.set_alert_style(&text), cx) else { return false };
            self.data = data;
            return true;
        }
        self.notify_change(
            key,
            |alert| {
                let mut look = Look::read(alert["message"].as_str().unwrap_or(""));
                change(&mut look);
                alert["message"] = look.write().into();
            },
            cx,
        )
    }
    pub(super) fn notify_search(&mut self, text: &str, cx: &mut Context<Self>) {
        if self.notify.search != text {
            self.notify.search = text.into();
            cx.notify();
        }
    }
    pub(super) fn notify_commit(&mut self, key: &str, raw: &str, cx: &mut Context<Self>) -> bool {
        // Leaving a box empty keeps what was there, and searching saves nothing.
        if key == SEARCH || raw.trim().is_empty() {
            return true;
        }
        if let Err(message) = validate(key, raw) {
            return self.refuse(key, message, cx);
        }
        match key {
            MESSAGE => self.notify_look(key, |look| look.text = to_saved(raw.trim()), cx),
            COLOR | STYLE_COLOR => self.notify_look(key, |look| look.color = typed_color(raw).ok(), cx),
            SECONDS => self.notify_change(key, |alert| alert["time_remaining"] = json!(many_seconds(raw).unwrap()), cx),
            REPEAT => self.notify_change(key, |alert| alert["rewarn_timeout"] = json!(whole(raw, 3600).unwrap()), cx),
            _ => self.notify_change(key, |alert| alert["required_stacks"] = json!(whole(raw, 999).unwrap() - 1), cx),
        }
    }
    fn notify_open(&mut self, at: Option<usize>) {
        self.notify.open = at;
        self.notify.search.clear();
        self.notify.making = false;
        self.notify.own = false;
        self.notify.more = false;
        self.notify.sort = match self.notify_alert() {
            Some((_, alert)) if is_buff(alert) => Sort::Buff,
            Some((_, alert)) if alert["skills"].is_null() || numbers(&alert["skills"]).is_empty() && !numbers(&alert["items"]).is_empty() => Sort::Item,
            _ => Sort::Skill,
        };
        self.notify_top();
    }
    fn notify_top(&mut self) {
        self.scroll.set_offset(gpui::point(px(0.), px(0.)));
    }
    fn notify_add(&mut self, sort: Sort, cx: &mut Context<Self>) {
        let new = match sort {
            Sort::Buff => {
                json!({"type":"Added","target":"Self","abnormalities":[],"message":Kind::Starts.messages()[0]})
            }
            _ => {
                let message = Kind::AlmostReady.messages()[0];
                json!({"type":"Expiring",sort.field():[],"message":message,"time_remaining":[3]})
            }
        };
        // At the top, where it is easy to find again.
        if self.notify_save("bn.add", "New alert", Edit::Insert { at: 0, new }, cx) {
            self.notify.removed = None;
            self.notify_open(Some(0));
        }
    }
    fn notify_remove(&mut self, cx: &mut Context<Self>) {
        let Some((at, old)) = self.notify_alert().map(|(at, alert)| (at, alert.clone())) else { return };
        if self.notify_save("bn.remove", "Alert removed", Edit::Remove { at, old: old.clone() }, cx) {
            self.notify.removed = Some((self.notify.class, at, old));
            self.notify_open(None);
        }
    }
    fn notify_undo(&mut self, cx: &mut Context<Self>) {
        let Some((class, at, new)) = self.notify.removed.clone() else { return };
        self.notify.class = class;
        if self.notify_save("bn.undo", "Alert put back", Edit::Insert { at, new }, cx) {
            self.notify.removed = None;
            self.notify_open(None);
        }
    }
    fn notify_kind(&mut self, next: Kind, cx: &mut Context<Self>) {
        let Some((_, alert)) = self.notify_alert() else { return };
        let (before, when) = kind(alert);
        if before == next {
            return;
        }
        // Nobody wants to be reminded in town.
        let when = if next.repeats() && !before.repeats() {
            When::Combat
        } else if whens(next).iter().any(|(known, _)| *known == when) {
            when
        } else {
            When::Always
        };
        let skills = self.notify.book.fit(self.notify.class, &numbers(&alert["skills"]), next);
        self.notify_follow(
            "bn.kind",
            |alert| {
                alert["type"] = type_name(next, when).into();
                if !skills.is_empty() {
                    alert["skills"] = json!(skills);
                }
            },
            cx,
        );
    }
    fn notify_pick(&mut self, sort: Sort, ids: &[u32], cx: &mut Context<Self>) {
        let Some((_, alert)) = self.notify_alert() else { return };
        let ids = match sort {
            Sort::Skill => self.notify.book.fit(self.notify.class, ids, kind(alert).0),
            _ => ids.to_vec(),
        };
        let mut all = numbers(&alert[sort.field()]);
        all.extend(ids.into_iter().filter(|id| !all.contains(id)).collect::<Vec<_>>());
        if self.notify_follow("bn.pick", |alert| alert[sort.field()] = json!(all), cx) {
            self.notify.search.clear();
        }
    }
    /// Changes the open alert. A ready-made message follows along.
    fn notify_follow(&mut self, key: &str, change: impl FnOnce(&mut Value), cx: &mut Context<Self>) -> bool {
        let Some((_, old)) = self.notify_alert() else { return false };
        let mut new = old.clone();
        change(&mut new);
        let ready = |alert: &Value| ready_messages(alert, &self.notify.book.all_chosen(self.notify.class, alert));
        let mut look = Look::read(old["message"].as_str().unwrap_or(""));
        if let Some(index) = ready(old).iter().position(|text| *text == look.text) {
            look.text = ready(&new).swap_remove(index);
            new["message"] = look.write().into();
        }
        self.notify_change(key, |alert| *alert = new, cx)
    }
    fn notify_unpick(&mut self, sort: Sort, ids: &[u32], cx: &mut Context<Self>) {
        self.notify_follow(
            "bn.pick",
            |alert| {
                let left: Vec<_> = numbers(&alert[sort.field()]).into_iter().filter(|id| !ids.contains(id)).collect();
                alert[sort.field()] = json!(left);
            },
            cx,
        );
    }

    pub(super) fn notify_tabs(&self, cx: &mut Context<Self>) -> gpui::Div {
        let mut tabs = div().flex().flex_wrap().flex_shrink_0().gap(px(6.));
        for class in std::iter::once(config::COMMON).chain(CLASSES) {
            let label = if class == config::COMMON { "All Classes".into() } else { title(class) };
            let open = move |view: &mut Self, _: &mut Context<Self>| {
                view.notify.class = class;
                view.notify_open(None);
                view.error = None;
            };
            tabs = tabs.child(self.push_button(format!("bn.tab.{class}"), label, self.notify.class == class, false, open, cx));
        }
        tabs
    }
    pub(super) fn notify_section(&self, on: bool, cx: &mut Context<Self>) -> Vec<gpui::AnyElement> {
        let mut cards = Vec::new();
        if !on {
            cards.push(self.mod_off("Battle Notify is off. Turn it on in My Mods."));
        }
        if self.error.as_ref().is_some_and(|(key, _)| !is_box(&self.id, key)) {
            cards.push(self.pot_card(false).children(self.pot_note("", cx)).into_any_element());
        }
        if self.notify.no_names {
            cards.push(self.pot_card(false).child(self.pot_text(
                "Names Are Missing",
                "Names and icons come with Shinra Meter, and they could not be read. You can still use numbers.",
            )).into_any_element());
        }
        if let Some((_, alert)) = self.notify_alert() {
            cards.extend(self.notify_editor(alert, cx));
        } else if self.notify.making {
            cards.push(self.notify_new(cx));
        } else {
            cards.push(self.notify_list(cx));
            cards.push(self.notify_style(cx));
        }
        cards
    }
    fn notify_list(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let whose = if self.notify.class == config::COMMON {
            "You get these on every class. Pick your class above to see its own alerts."
        } else {
            "You only get these on this class."
        };
        let mut head = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .child(self.pot_text("Your Alerts", whose));
        if self.notify.removed.is_some() {
            head = head.child(self.push_button("bn.undo".into(), "Undo Remove".into(), false, false, |view, cx| view.notify_undo(cx), cx));
        }
        head = head.child(self.main_button(
            "bn.new",
            "+ New Alert",
            false,
            |view, _| {
                view.notify.making = true;
                view.notify_top();
            },
            cx,
        ));
        let mut list = self.pot_card(false).py(px(12.)).child(head);
        let alerts = self.data[self.notify.class].as_array().map(Vec::as_slice).unwrap_or_default();
        if alerts.iter().all(Value::is_null) {
            list = list.child(self.fps_small("No alerts here yet. Press New Alert to make your first one."));
        }
        for (at, alert) in alerts.iter().enumerate().filter(|(_, alert)| !alert.is_null()) {
            list = list.child(self.notify_row(at, alert, cx));
        }
        list.into_any_element()
    }
    /// The first question of a new alert.
    fn notify_new(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let mut choices = div().flex().flex_wrap().gap(px(10.));
        for (sort, title, tip) in [
            (Sort::Skill, "One of My Skills", "Like: \"Your skill is ready again.\""),
            (Sort::Buff, "A Buff or Debuff", "Like: \"Your buff runs out in 5 seconds.\""),
            (Sort::Item, "An Item I Use", "Like: \"Your potion is ready again.\""),
        ] {
            // Skill numbers mean something else on every class.
            if sort != Sort::Skill || self.notify.class != config::COMMON {
                choices = choices.child(self.notify_tile(
                    format!("bn.new.{sort:?}"),
                    title,
                    tip,
                    false,
                    move |view, cx| view.notify_add(sort, cx),
                    cx,
                ));
            }
        }
        self.pot_card(false)
            .py(px(14.))
            .gap(px(12.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .child(self.pot_text("What do you want to be told about?", "Pick one. You can change everything later."))
                    .child(self.push_button("bn.back".into(), "Back".into(), false, false, |view, _| view.notify_open(None), cx)),
            )
            .child(choices)
            .when(self.notify.class == config::COMMON, |card| {
                card.child(self.fps_small("Want an alert for a skill? Pick your class above first."))
            })
            .into_any_element()
    }
    /// A big choice with a line that explains it.
    fn notify_tile(
        &self,
        key: String,
        title: &'static str,
        tip: &'static str,
        on: bool,
        press: impl Fn(&mut Self, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let p = self.colors;
        let tile = div()
            .debug_selector(|| key.clone())
            .id(SharedString::from(key))
            .w(px(250.))
            .flex()
            .flex_col()
            .gap(px(3.))
            .px(px(14.))
            .py(px(10.))
            .rounded(px(p.pick(10., 13.)))
            .border_1()
            .border_color(p.choice_edge(on))
            .bg(p.choice(on))
            .tab_index(0)
            .cursor_pointer()
            .hover(move |s| s.bg(p.hover(on, 0x24)))
            .focus_visible(move |s| p.focus(s))
            .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).child(title))
            .child(self.fps_small(tip));
        let press = move |view: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
            if view.finish_or_refocus(window, cx) {
                press(view, cx);
                cx.notify();
            }
        };
        cards::on_press(tile, press, cx)
    }
    fn notify_style(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let look = style(&self.data);
        let hidden = !look.places.contains(&true);
        self.pot_card(false)
            .py(px(12.))
            .gap(px(10.))
            .child(self.pot_text("Where Do Alerts Show Up?", "This is for all your alerts, on every class."))
            .child(self.notify_places("bn.style", &look, cx))
            .child(self.notify_colors("bn.style", &look, STYLE_COLOR, cx))
            .when(hidden, |card| {
                card.child(self.fps_small("Nothing is picked, so you won't see your alerts. Pick at least one."))
            })
            .children(self.pot_note(STYLE_COLOR, cx))
            .into_any_element()
    }
    fn notify_line(&self, label: &'static str) -> gpui::Div {
        div().flex().items_center().gap(px(12.)).child(
            div().w(px(150.)).flex_shrink_0().text_sm().text_color(rgb(self.colors.muted)).child(label),
        )
    }
    fn notify_places(&self, prefix: &'static str, look: &Look, cx: &mut Context<Self>) -> gpui::Div {
        let mut row = self.fps_wrap();
        if prefix != "bn.style" {
            let none = !look.places.contains(&true);
            row = row.child(self.push_button(
                format!("{prefix}.place.same"),
                "Like My Other Alerts".into(),
                none,
                false,
                move |view, cx| {
                    view.notify_look(prefix, |look| look.places = [false; 3], cx);
                },
                cx,
            ));
        }
        for (index, (name, label)) in PLACES.into_iter().enumerate() {
            row = row.child(self.push_button(
                format!("{prefix}.place.{name}"),
                label.into(),
                look.places[index],
                false,
                move |view, cx| {
                    view.notify_look(prefix, |look| look.places[index] = !look.places[index], cx);
                },
                cx,
            ));
        }
        row
    }
    fn notify_colors(&self, prefix: &'static str, look: &Look, typed: &'static str, cx: &mut Context<Self>) -> gpui::Div {
        let p = self.colors;
        let mut row = self.fps_wrap().items_center();
        if prefix != "bn.style" {
            row = row.child(self.push_button(
                format!("{prefix}.color.same"),
                "Like My Other Alerts".into(),
                look.color.is_none(),
                false,
                move |view, cx| {
                    view.notify_look(prefix, |look| look.color = None, cx);
                },
                cx,
            ));
        }
        for name in COLORS {
            let on = look.color.as_deref() == Some(name);
            let key = format!("{prefix}.color.{name}");
            let swatch = div()
                .debug_selector(|| key.clone())
                .id(SharedString::from(key))
                .size(px(26.))
                .flex_shrink_0()
                .rounded_full()
                .border_2()
                .border_color(if on { rgb(p.accent).into() } else { p.pick(tint(p.ink, 0x18), p.edge()) })
                .p(px(3.))
                .tab_index(0)
                .cursor_pointer()
                .hover(move |s| s.border_color(tint(p.accent, 0xa8)))
                .focus_visible(move |s| p.focus(s))
                .child(div().size_full().rounded_full().bg(rgb(color_value(name))));
            let choose = move |view: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
                if view.finish_or_refocus(window, cx) {
                    view.notify_look(prefix, |look| look.color = Some(name.into()), cx);
                }
            };
            row = row.child(cards::on_press(swatch, choose, cx));
        }
        let own = look.color.clone().filter(|color| color.starts_with('#'));
        row.child(self.pot_box(typed.into(), own.unwrap_or_default(), "Or type #FF8800", 140., false, cx))
    }
    /// The message like in the game.
    fn notify_sample(&self, alert: &Value) -> gpui::Div {
        let icon = self.notify.book.all_chosen(self.notify.class, alert).first().map(|(_, thing)| thing.icon.clone());
        let mut sample = div()
            .flex()
            .items_center()
            .gap(px(5.))
            .min_w_0()
            .max_w(px(330.))
            .overflow_hidden()
            .px(px(10.))
            .py(px(4.))
            .rounded(px(7.))
            .bg(self.colors.pick(gpui::rgba(0x0b0d12d0), rgb(cards::GAME)))
            .text_sm()
            .font_weight(FontWeight::SEMIBOLD);
        for piece in pieces(alert, &style(&self.data)) {
            sample = match piece {
                Piece::Icon => sample.child(picture(icon.as_deref().unwrap_or(""), 22., false)),
                Piece::Text(text, color) => sample.child(div().truncate().text_color(rgb(color)).child(text)),
            };
        }
        sample
    }
    fn notify_row(&self, at: usize, alert: &Value, cx: &mut Context<Self>) -> gpui::Div {
        let things = self.notify.book.all_chosen(self.notify.class, alert);
        let on = config::is_on(alert);
        div()
            .flex()
            .items_center()
            .gap(px(12.))
            .pt(px(8.))
            .border_t_1()
            .border_color(self.colors.line())
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .items_center()
                    .gap(px(12.))
                    .when(!on, |row| row.opacity(0.45))
                    .child(picture(things.first().map_or("", |(_, thing)| thing.icon.as_str()), 30., self.colors.slate))
                    .child(div().flex_1().min_w_0().text_sm().child(sentence(alert, &things)))
                    .child(self.notify_sample(alert)),
            )
            .child(self.on_button(
                format!("bn.on.{at}"),
                on,
                false,
                move |view, cx| {
                    view.notify_change_at(
                        at,
                        "bn.on",
                        |alert| {
                            if on {
                                alert[config::ENABLED] = false.into();
                            } else if let Some(alert) = alert.as_object_mut() {
                                alert.remove(config::ENABLED);
                            }
                        },
                        cx,
                    );
                },
                cx,
            ))
            .child(self.push_button(
                format!("bn.edit.{at}"),
                "Change".into(),
                false,
                false,
                move |view, _| view.notify_open(Some(at)),
                cx,
            ))
    }
    /// A card with one question.
    fn notify_step(&self, number: &'static str, question: &'static str) -> gpui::Div {
        let p = self.colors;
        self.pot_card(false).py(px(14.)).gap(px(12.)).child(
            div()
                .flex()
                .items_center()
                .gap(px(10.))
                .child(
                    div()
                        .size(px(26.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded_full()
                        .bg(p.pick(tint(p.accent, 0x40), rgb(slate::peach()).into()))
                        .when(p.slate, |circle| circle.text_color(rgb(slate::peach_ink())))
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(number),
                )
                .child(div().text_size(px(16.)).font_weight(FontWeight::SEMIBOLD).child(question)),
        )
    }
    /// Numbers to click. Ones that were typed are listed too.
    fn notify_numbers(
        &self,
        key: &'static str,
        usual: &[u32],
        picked: &[u32],
        label: impl Fn(u32) -> String,
        press: impl Fn(&mut Self, u32, &mut Context<Self>) + Clone + 'static,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let mut all: Vec<u32> = usual.iter().chain(picked).copied().collect();
        all.sort_unstable();
        all.dedup();
        let mut row = self.fps_wrap();
        for number in all {
            let press = press.clone();
            row = row.child(self.push_button(
                format!("{key}.{number}"),
                label(number),
                picked.contains(&number),
                false,
                move |view, cx| press(view, number, cx),
                cx,
            ));
        }
        row
    }
    fn notify_editor(&self, alert: &Value, cx: &mut Context<Self>) -> Vec<gpui::AnyElement> {
        let sort = self.notify.sort;
        let buff = sort == Sort::Buff;
        let (now, when) = kind(alert);
        let look = Look::read(alert["message"].as_str().unwrap_or(""));
        let things = self.notify.book.all_chosen(self.notify.class, alert);
        let small = |text: &'static str| div().text_sm().child(text);

        let summary = self
            .pot_card(true)
            .py(px(12.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .child(div().text_size(px(16.)).font_weight(FontWeight::SEMIBOLD).child(sentence(alert, &things)))
                            .child(self.fps_small("You will see this in game:")),
                    )
                    .child(self.notify_sample(alert))
                    .child(self.main_button("bn.done", "Done", false, |view, _| view.notify_open(None), cx)),
            );

        // 1: what it watches.
        let mut what = self.notify_step("1", match sort {
            Sort::Buff => "Which buff or debuff?",
            Sort::Skill => "Which skill?",
            Sort::Item => "Which item?",
        });
        if !things.is_empty() {
            let mut chosen = self.fps_wrap();
            for (index, (sort, thing)) in things.iter().enumerate() {
                let (sort, ids) = (*sort, thing.ids.clone());
                chosen = chosen.child(self.push_button(
                    format!("bn.chosen.{index}"),
                    format!("{}  ×", thing.name),
                    true,
                    false,
                    move |view, cx| view.notify_unpick(sort, &ids, cx),
                    cx,
                ));
            }
            what = what.child(chosen);
        }
        let hint = match sort {
            Sort::Buff => "Search by name",
            Sort::Skill => "Search by name",
            Sort::Item => "Type the item number",
        };
        what = what.child(
            div()
                .flex()
                .items_center()
                .gap(px(10.))
                .child(self.pot_box(SEARCH.into(), self.notify.search.clone(), hint, 280., false, cx))
                .child(self.fps_small(match (sort, things.is_empty()) {
                    (Sort::Item, _) => "Don't know the number? With AutoPOT on, type \"pot id\" in the Toolbox chat channel and Shift + left-click the item.",
                    (_, true) => "Type a few letters, then click it in the list.",
                    (_, false) => "Want to add another one? Search for it here.",
                })),
        );
        if !self.notify.search.trim().is_empty() {
            what = what.child(self.notify_found(sort, cx));
        }

        // 2: when it is shown.
        let mut time = self.notify_step("2", "When do you want to be told?");
        if buff {
            let mut who = self.fps_wrap().items_center();
            for (index, (saved, label)) in TARGETS.into_iter().enumerate() {
                who = who.child(self.push_button(
                    format!("bn.target.{saved}"),
                    label.into(),
                    target(alert) == index,
                    false,
                    move |view, cx| {
                        view.notify_change("bn.target", |alert| alert["target"] = saved.into(), cx);
                    },
                    cx,
                ));
            }
            time = time.child(small("Who has it?")).child(who).child(small("What happens?"));
        }
        let mut kinds = div().flex().flex_wrap().gap(px(10.));
        for &choice in if buff { &Kind::BUFF[..] } else { &Kind::COOLDOWN[..] } {
            // Only skills can be reset.
            if choice != Kind::Reset || sort == Sort::Skill || now == Kind::Reset {
                let (title, tip) = choice.words();
                kinds = kinds.child(self.notify_tile(
                    format!("bn.kind.{choice:?}"),
                    title,
                    tip,
                    now == choice,
                    move |view, cx| view.notify_kind(choice, cx),
                    cx,
                ));
            }
        }
        time = time.child(kinds);
        if now.counts_down() {
            let picked = seconds(alert);
            time = time.child(small("How many seconds before? You can pick more than one.")).child(self.notify_numbers(
                "bn.second",
                &[1, 2, 3, 5, 10, 15, 30, 60],
                &picked,
                |number| number.to_string(),
                |view, number, cx| {
                    view.notify_change(
                        "bn.second",
                        |alert| {
                            let mut all = seconds(alert);
                            match all.iter().position(|known| *known == number) {
                                // One must stay.
                                Some(at) if all.len() > 1 => drop(all.remove(at)),
                                Some(_) => {}
                                None => all.push(number),
                            }
                            all.sort_unstable_by(|a, b| b.cmp(a));
                            alert["time_remaining"] = json!(all);
                        },
                        cx,
                    );
                },
                cx,
            ));
        }
        if now == Kind::Stacks {
            // The mod wants more than the saved number.
            time = time.child(small("At how many stacks?")).child(self.notify_numbers(
                "bn.stack",
                &[2, 3, 4, 5, 6, 8, 10],
                &[number(alert, "required_stacks", 1) + 1],
                |number| format!("{number} or more"),
                |view, number, cx| {
                    view.notify_change("bn.stack", |alert| alert["required_stacks"] = json!(number - 1), cx);
                },
                cx,
            ));
        }
        if now.repeats() {
            time = time.child(small("How often should it remind you?")).child(self.notify_numbers(
                "bn.again",
                &[3, 5, 10, 20, 30, 60],
                &[number(alert, "rewarn_timeout", 5)],
                |number| format!("Every {number} seconds"),
                |view, number, cx| {
                    view.notify_change("bn.again", |alert| alert["rewarn_timeout"] = json!(number), cx);
                },
                cx,
            ));
        }
        if !whens(now).is_empty() {
            let mut row = self.fps_wrap();
            for &(choice, label) in whens(now) {
                row = row.child(self.push_button(
                    format!("bn.when.{choice:?}"),
                    label.into(),
                    when == choice,
                    false,
                    move |view, cx| {
                        view.notify_change("bn.when", |alert| alert["type"] = type_name(now, choice).into(), cx);
                    },
                    cx,
                ));
            }
            time = time.child(small("Tell me:")).child(row);
        }

        // 3: what it says.
        let ready = ready_messages(alert, &things);
        let own = self.notify.own || !ready.contains(&look.text);
        let mut says = self.notify_step("3", "What should it say?");
        let mut choices = div().flex().flex_wrap().items_center().gap(px(10.));
        for (index, text) in ready.into_iter().enumerate() {
            let mut sample = alert.clone();
            sample["message"] = Look { text: text.clone(), ..look.clone() }.write().into();
            choices = choices.child(self.notify_choice(
                format!("bn.says.{index}"),
                self.notify_sample(&sample),
                !own && look.text == text,
                move |view, cx| {
                    view.notify.own = false;
                    view.notify_look("bn.says", |look| look.text = text.clone(), cx);
                },
                cx,
            ));
        }
        says = says.child(choices.child(self.push_button(
            "bn.own".into(),
            "Write My Own".into(),
            own,
            false,
            |view, _| view.notify.own = true,
            cx,
        )));
        if own {
            let mut adds = self.fps_wrap().items_center().child(self.pot_box(
                MESSAGE.into(),
                to_shown(&look.text),
                "Type a message",
                280.,
                false,
                cx,
            ));
            for (saved, label) in blanks(alert).into_iter().filter(|(saved, _)| !look.text.contains(saved)) {
                adds = adds.child(self.push_button(
                    format!("bn.blank.{}", saved.trim_matches(['{', '}'])),
                    format!("+ {label}"),
                    false,
                    false,
                    move |view, cx| {
                        view.notify_look("bn.blank", |look| look.text = format!("{} {saved}", look.text).trim().into(), cx);
                    },
                    cx,
                ));
            }
            says = says
                .child(adds)
                .child(self.fps_small("The game fills in the words between { and }. Click a + button to add one."))
                .children(self.pot_note(MESSAGE, cx));
        }

        // What most people never need.
        let more = self.notify.more;
        let mut last = self.pot_card(false).py(px(12.)).gap(px(10.)).child(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(self.push_button(
                    "bn.more".into(),
                    if more { "Hide Extra Options" } else { "Extra Options" }.into(),
                    more,
                    false,
                    move |view, _| view.notify.more = !more,
                    cx,
                ))
                .child(div().flex_1())
                .child(self.push_button("bn.remove".into(), "Remove This Alert".into(), false, false, |view, cx| view.notify_remove(cx), cx)),
        );
        if more {
            last = last
                .child(self.notify_line("Where it shows up").child(self.notify_places("bn.own", &look, cx)))
                .child(self.notify_line("Color").child(self.notify_colors("bn.own", &look, COLOR, cx)))
                .children(self.pot_note(COLOR, cx));
            let mut typed = |label, key: &'static str, text: String, last: gpui::Div| {
                last.child(self.notify_line(label).child(self.pot_box(key.into(), text, "", 140., false, cx)))
                    .children(self.pot_note(key, cx))
            };
            if now.counts_down() {
                last = typed("Type the seconds", SECONDS, joined(&seconds(alert)), last);
            }
            if now == Kind::Stacks {
                last = typed("Type the stacks", STACKS, (number(alert, "required_stacks", 1) + 1).to_string(), last);
            }
            if now.repeats() {
                last = typed("Remind me every (s)", REPEAT, number(alert, "rewarn_timeout", 5).to_string(), last);
            }
        }
        [summary, what, time, says, last].into_iter().map(IntoElement::into_any_element).collect()
    }
    /// A message to pick by how it looks.
    fn notify_choice(
        &self,
        key: String,
        sample: gpui::Div,
        on: bool,
        press: impl Fn(&mut Self, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let p = self.colors;
        let choice = div()
            .debug_selector(|| key.clone())
            .id(SharedString::from(key))
            .p(px(5.))
            .rounded(px(p.pick(10., 13.)))
            .border_1()
            .border_color(p.choice_edge(on))
            .bg(p.choice(on))
            .tab_index(0)
            .cursor_pointer()
            .hover(move |s| s.bg(p.hover(on, 0x24)))
            .focus_visible(move |s| p.focus(s))
            .child(sample);
        let press = move |view: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
            if view.finish_or_refocus(window, cx) {
                press(view, cx);
                cx.notify();
            }
        };
        cards::on_press(choice, press, cx)
    }
    fn notify_found(&self, sort: Sort, cx: &mut Context<Self>) -> gpui::AnyElement {
        let p = self.colors;
        let found = self.notify.book.find(self.notify.class, sort, &self.notify.search);
        let mut list = div()
            .id("bn.found")
            .max_h(px(260.))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .rounded(px(p.pick(8., 9.)))
            .border_1()
            .border_color(p.edge());
        if found.is_empty() {
            let text = if sort == Sort::Item { "Type the item's number, like 98267." } else { "Nothing found." };
            return list.p(px(10.)).child(self.fps_small(text)).into_any_element();
        }
        for (index, thing) in found.into_iter().enumerate() {
            let key = format!("bn.found.{index}");
            let ids = thing.ids;
            let row = div()
                .debug_selector(|| key.clone())
                .id(SharedString::from(key))
                .flex()
                .flex_shrink_0()
                .items_center()
                .gap(px(10.))
                .px(px(10.))
                .py(px(6.))
                .tab_index(0)
                .cursor_pointer()
                .hover(move |s| s.bg(p.hover(false, 0x24)))
                .focus_visible(move |s| s.bg(p.hover(false, 0x24)))
                .child(picture(&thing.icon, 26., p.slate))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(div().truncate().text_sm().child(thing.name))
                        .when(!thing.about.is_empty(), |text| {
                            text.child(div().truncate().small(p).text_color(rgb(p.muted)).child(thing.about))
                        }),
                );
            let pick = move |view: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
                if view.finish_or_refocus(window, cx) {
                    view.notify_pick(sort, &ids, cx);
                }
            };
            list = list.child(cards::on_press(row, pick, cx));
        }
        list.into_any_element()
    }
    #[cfg(feature = "ui-verify")]
    pub(crate) fn preview_notify(&mut self, state: &str, cx: &mut Context<Self>) {
        // "class", "class/alert" or "class/alert/search"
        let mut parts = state.split('/');
        let class = parts.next().unwrap_or("");
        self.notify.class = CLASSES.into_iter().find(|name| *name == class).unwrap_or(config::COMMON);
        self.notify_open(parts.next().and_then(|at| at.parse().ok()));
        self.notify.search = parts.next().unwrap_or("").into();
        self.notify.making = state.ends_with("/new");
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use toolbox_native::battle::events::Event;

    #[test]
    fn a_message_keeps_its_words_when_its_look_is_taken_apart() {
        let look = Look::read("{chat}{notice}{red}{icon} Reset {blue}now");
        assert_eq!((look.places, look.color.as_deref()), ([false, true, true], Some("red")));
        assert_eq!(look.text, "{icon} Reset {blue}now");
        assert_eq!(look.write(), "{notice}{chat}{red}{icon} Reset {blue}now");
        let plain = Look::read("{icon} {duration} ");
        assert_eq!((plain.places, plain.color.clone(), plain.write()), ([false; 3], None, "{icon} {duration}".into()));
        assert_eq!(Look::read("{#FF8800}hi").color.as_deref(), Some("#ff8800"));
        assert_eq!(to_saved(&to_shown("{icon} {duration} {nextEnrage}")), "{icon} {duration} {nextEnrage}");
    }
    #[test]
    fn every_choice_is_one_the_mod_knows() {
        for (kinds, field) in [(&Kind::BUFF[..], "abnormalities"), (&Kind::COOLDOWN[..], "skills")] {
            for &choice in kinds {
                for when in std::iter::once(When::Always).chain(whens(choice).iter().map(|(when, _)| *when)) {
                    let mut alert = json!({"type":type_name(choice, when),"target":"Self","message":choice.messages()[0]});
                    alert[field] = json!([100100]);
                    Event::compile(&alert).unwrap();
                    assert_eq!(kind(&alert), (choice, when));
                    let things = Book::default().all_chosen("warrior", &alert);
                    assert!(sentence(&alert, &things).contains("100100"));
                    assert!(ready_messages(&alert, &things).iter().all(|text| !text.contains('@')));
                }
            }
        }
        assert_eq!(kind(&json!({"type":"AddedorRefreshed","abnormalities":1})), (Kind::Stacks, When::Always));
    }
    #[test]
    fn typed_numbers_and_colors_are_checked() {
        assert_eq!(many_seconds("3, 10 5,3"), Ok(vec![10, 5, 3]));
        assert_eq!(whole(" 7s ", 10), Ok(7));
        assert_eq!(typed_color("FF8800").as_deref(), Ok("#ff8800"));
        for (key, bad) in [(SECONDS, "0"), (SECONDS, "soon"), (SECONDS, ","), (REPEAT, "0"), (REPEAT, "2.5"), (STACKS, "1000"), (STACKS, "1"), (COLOR, "#12345g")] {
            assert!(validate(key, bad).is_err(), "{key} {bad}");
        }
    }
}

#[cfg(all(test, feature = "ui-verify", feature = "shinra-preview"))]
mod page_tests {
    use super::*;

    fn open(class: &str) -> anyhow::Result<page_test::Page> {
        page_test::Page::open_with(config::ID, &format!("config/{class}.json"), 3000., |file| {
            let folder = file.parent().unwrap();
            std::fs::create_dir_all(folder)?;
            let release = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../release/modules/battle-notify/config");
            for shipped in std::fs::read_dir(release)? {
                let shipped = shipped?;
                std::fs::copy(shipped.path(), folder.join(shipped.file_name()))?;
            }
            let modules = folder.parent().unwrap().parent().unwrap();
            crate::meter_events_names::tests::write_data(&modules.join("shinra-meter-asura/resources/data"));
            Ok(())
        })
    }

    #[test]
    fn a_skill_alert_can_be_made_changed_and_removed() -> anyhow::Result<()> {
        let mut page = open("gunner")?;
        page.settle();
        page.click_saves_nothing("bn.tab.gunner");
        let before = page.saved();
        let first = |page: &page_test::Page| page.saved()[0].clone();
        page.click("bn.new");
        page.click("bn.new.Skill");
        assert_eq!(page.saved().as_array().unwrap().len(), before.as_array().unwrap().len() + 1);
        page.click_saves_nothing(SEARCH);
        page.type_text("blank");
        page.click("bn.found.0");
        assert_eq!(first(&page)["skills"], json!([40800]));
        assert!(!page.shows("bn.found.0"), "The search is done");

        page.click("bn.when.Combat");
        assert_eq!(first(&page)["type"], "ExpiringDuringCombat");
        page.click("bn.second.10");
        page.click("bn.second.3");
        assert_eq!(first(&page)["time_remaining"], json!([10]));
        page.click_saves_nothing("bn.second.10");
        page.click_saves_nothing("bn.more");
        page.enter(SECONDS, "7 10");
        assert_eq!(first(&page)["time_remaining"], json!([10, 7]));
        page.click("bn.second.7");
        assert_eq!(first(&page)["time_remaining"], json!([10]));
        page.click("bn.says.1");
        assert_eq!(first(&page)["message"], "Point Blank ready in {duration}");
        page.click("bn.kind.Ready");
        assert_eq!((&first(&page)["type"], &first(&page)["message"]), (&json!("ReadyDuringCombat"), &json!("Point Blank is ready")));
        page.click("bn.when.Enrage");
        page.enter(REPEAT, "9");
        assert_eq!((&first(&page)["type"], &first(&page)["rewarn_timeout"]), (&json!("ReadyDuringEnrage"), &json!(9)));
        page.click("bn.again.10");
        assert_eq!(first(&page)["rewarn_timeout"], 10);
        page.click("bn.when.Always");
        page.click("bn.kind.Reset");
        assert_eq!((&first(&page)["type"], &first(&page)["message"]), (&json!("Reset"), &json!("Point Blank reset")));

        page.click_saves_nothing("bn.own");
        page.enter(MESSAGE, "Blank!");
        page.click("bn.blank.icon");
        page.click("bn.own.place.chat");
        page.click("bn.own.color.green");
        assert_eq!(first(&page)["message"], "{chat}{green}Blank! {icon}");
        page.enter(COLOR, "ff8800");
        page.click("bn.own.place.same");
        assert_eq!(first(&page)["message"], "{#ff8800}Blank! {icon}");
        page.click("bn.own.color.same");
        assert_eq!(first(&page)["message"], "Blank! {icon}");

        page.click("bn.done");
        page.click("bn.on.0");
        assert_eq!(first(&page)["enabled"], false);
        page.click("bn.on.0");
        assert_eq!(first(&page)["enabled"], Value::Null);
        page.click("bn.edit.0");
        let made = page.saved();
        page.click("bn.remove");
        assert_eq!(page.saved(), before, "The other alerts are untouched");
        page.click("bn.undo");
        assert_eq!(page.saved(), made);

        page.click("bn.new");
        page.click_saves_nothing("bn.back");
        page.click("bn.new");
        page.click("bn.new.Item");
        page.click_saves_nothing(SEARCH);
        page.type_text("98267");
        page.click("bn.found.0");
        assert_eq!((&first(&page)["items"], &first(&page)["skills"]), (&json!([98267]), &Value::Null));
        assert!(page.shows("bn.kind.Ready") && !page.shows("bn.kind.Reset"));
        page.click("bn.chosen.0");
        assert_eq!(first(&page)["items"], json!([]));
        assert_eq!(page.error(), None);
        page.close()
    }
    #[test]
    fn a_buff_alert_and_the_look_of_all_alerts_are_saved() -> anyhow::Result<()> {
        let mut page = open("common")?;
        page.settle();
        let first = |page: &page_test::Page| page.saved()[0].clone();
        page.click("bn.new");
        assert!(!page.shows("bn.new.Skill"));
        page.click("bn.new.Buff");
        page.click_saves_nothing("bn.more");
        page.click_saves_nothing(SEARCH);
        page.type_text("kaia");
        page.click("bn.found.0");
        assert_eq!(first(&page)["abnormalities"], json!([800300, 800301]));
        page.click_saves_nothing(SEARCH);
        page.type_text("enrage");
        page.click("bn.found.0");
        assert_eq!(first(&page)["abnormalities"], json!([800300, 800301, ENRAGE]));
        page.click("bn.chosen.0");
        assert_eq!(first(&page)["abnormalities"], json!([ENRAGE]));
        for (saved, _) in TARGETS {
            page.click(&format!("bn.target.{saved}"));
            assert_eq!(first(&page)["target"], saved);
        }
        for (choice, name) in
            [("Stacks", "AddedOrRefreshed"), ("Ending", "Expiring"), ("Ends", "Removed"), ("Missing", "MissingDuringCombat"), ("Starts", "Added")]
        {
            page.click(&format!("bn.kind.{choice}"));
            assert_eq!(first(&page)["type"], name);
            if choice == "Stacks" {
                page.enter(STACKS, "7");
                assert_eq!(first(&page)["required_stacks"], 6);
                page.click("bn.stack.5");
                assert_eq!(first(&page)["required_stacks"], 4);
            }
        }
        page.click("bn.own");
        page.enter(MESSAGE, "Go {time left}");
        assert_eq!(first(&page)["message"], "Go {duration}");
        page.close()?;

        let mut page = open("common_styling")?;
        page.click("bn.style.place.chat");
        page.click("bn.style.color.violet");
        assert_eq!(page.saved(), "{alert}{chat}{violet}");
        page.enter(STYLE_COLOR, "#123456");
        page.click("bn.style.place.alert");
        page.click("bn.style.place.chat");
        page.click("bn.style.place.notice");
        assert_eq!(page.saved(), "{notice}{#123456}");
        page.close()
    }
}
