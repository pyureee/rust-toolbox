//! The page of Translate Chat AI. It shares nothing with the page of Translate Chat.
use super::*;
use serde_json::json;
use std::{
    time::{SystemTime, UNIX_EPOCH},
};
use toolbox_native::screens::Desk;
use toolbox_native::translate_ai::{
    cache::Cache,
    options,
    services::{self, Pick, Provider, Refused, Service, Way},
    text::INTERFACE,
    thinking,
    translate::{self, now},
    AUTO, ID, LANGUAGES,
};

const FROM: &str = "sourceLang";
const TO: &str = "targetLang";
const SEND: &str = "sendMode";
const SEND_TO: &str = "sendLang";
const REMEMBER: &str = "useCache";
const LINES: &str = "interfaceLanguage";
const ORIGINAL: &str = "context.includeOriginal";

const NAME: &str = "ai.new.name";
const ADDRESS: &str = "ai.new.address";
const KEY: &str = "ai.new.key";
const OWN_ADDRESS: &str = "ai.own.address";
const OWN_KEY: &str = "ai.own.key";
const OWN_MODEL: &str = "ai.own.model";
pub(super) const FIND_MODEL: &str = "ai.own.find";
const FIND: &str = "ai.memory.find";
const BOXES: [&str; 8] = [NAME, ADDRESS, KEY, OWN_ADDRESS, OWN_KEY, OWN_MODEL, FIND_MODEL, FIND];

/// How many of the models that a service has are listed at once.
const MODELS: usize = 60;

/// (setting, box, title, tip, choices as (value, label))
type Limit = (&'static str, &'static str, &'static str, &'static str, &'static [(f64, &'static str)]);
const LIMITS: [Limit; 4] = [
    ("cache.maxSize", "ai.limit.size", "Remember at Most", "The oldest ones go first when it is full.",
        &[(5000., "5,000"), (10000., "10,000"), (20000., "20,000"), (50000., "50,000")]),
    ("cache.cleanupPercentage", "ai.limit.cleanup", "When Full, Make Room", "How much of it is thrown away in one go, in percent.",
        &[(0.1, "10%"), (0.2, "20%"), (0.3, "30%"), (0.5, "50%")]),
    ("cache.autoSaveInterval", "ai.limit.interval", "Save Every", "In minutes. Off saves only when you leave the game.",
        &[(0., "Off"), (5., "5 min"), (10., "10 min"), (30., "30 min"), (60., "60 min")]),
    ("cache.writeThreshold", "ai.limit.write", "Save Sooner After", "Saves early once there are this many new ones.",
        &[(20., "20 new"), (50., "50 new"), (100., "100 new"), (200., "200 new")]),
];
const PERCENT: &str = "cache.cleanupPercentage";

struct Preset {
    label: &'static str,
    name: &'static str,
    address: &'static str,
    provider: Provider,
}
const fn ai(label: &'static str, name: &'static str, address: &'static str) -> Preset {
    Preset { label, name, address, provider: Provider::Ai }
}
const PRESETS: [Preset; 8] = [
    ai("OpenAI", "openai", "https://api.openai.com/v1"),
    ai("Gemini", "gemini", "https://generativelanguage.googleapis.com/v1beta/openai"),
    ai("DeepSeek", "deepseek", "https://api.deepseek.com/v1"),
    ai("OpenRouter", "openrouter", "https://openrouter.ai/api/v1"),
    ai("SiliconFlow", "siliconflow", "https://api.siliconflow.cn/v1"),
    Preset { label: "DeepL Free", name: "deepl-free", address: "https://api-free.deepl.com", provider: Provider::DeepL },
    Preset { label: "DeepL Pro", name: "deepl-pro", address: "https://api.deepl.com", provider: Provider::DeepL },
    ai("Something Else", "", ""),
];
const SEEN: [u64; 14] = [0, 3, 5, 10, 15, 20, 30, 50, 100, 200, 300, 500, 1000, 2000];

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) enum Tab {
    #[default]
    Chat,
    Services,
    Memory,
    More,
}
impl Tab {
    const ALL: [(Self, &'static str); 4] =
        [(Self::Chat, "Chat"), (Self::Services, "Your Services"), (Self::Memory, "Memory"), (Self::More, "More")];
}
/// The one list that is open.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Menu {
    Language(&'static str),
    Service(Way),
    Model(Way),
    Thinking(Way),
    Seen(Way),
}
impl Menu {
    fn key(self) -> String {
        match self {
            Self::Language(key) => key.into(),
            Self::Service(way) => format!("ai.{}.service", way.key()),
            Self::Model(way) => format!("ai.{}.model", way.key()),
            Self::Thinking(way) => format!("ai.{}.thinking", way.key()),
            Self::Seen(way) => format!("ai.{}.seen", way.key()),
        }
    }
}
/// Something asked of a service, and what came back.
#[derive(Clone)]
enum Answer<T> {
    Waiting(u64),
    Good(T),
    Bad(String),
}
/// What is about to be thrown away, once that is confirmed.
#[derive(Clone, Debug, PartialEq)]
enum Forget {
    Service(String),
    /// Remembered translations: by what, and which.
    Memory(&'static str, String),
    Messages(Option<String>),
}
#[derive(Default)]
struct New {
    preset: Option<usize>,
    name: String,
    address: String,
    key: String,
}
#[derive(Default)]
pub(super) struct Page {
    tab: Tab,
    menu: Option<Menu>,
    new: New,
    /// The added service whose details are open.
    own: Option<String>,
    find_model: String,
    models: BTreeMap<String, Answer<Vec<String>>>,
    tests: BTreeMap<String, Answer<(String, u128)>>,
    forget: Option<Forget>,
    /// Languages to forget are listed.
    languages: bool,
    fine: bool,
    find: String,
    /// The number of the last question to the memory, until its answer is here.
    asked: u64,
    waits: bool,
    answer: Value,
    /// How many translations are remembered, while no game runs.
    stats: Value,
    /// The mod in a running game.
    desk: Option<Arc<Desk>>,
    shown: Option<Arc<Value>>,
    watching: bool,
    /// A pretend game is shown, which the running one must not replace.
    #[cfg(feature = "ui-verify")]
    preview: bool,
    channel: Option<String>,
}
impl Page {
    fn live(&self, key: &str) -> &Value {
        self.shown.as_deref().map_or(&Value::Null, |view| &view[key])
    }
    fn watch(&mut self, page: u64) {
        self.watching = page > 0;
        if let Some(desk) = &self.desk {
            desk.send(json!({"page":page,"channel":self.channel}));
        }
    }
    fn next(&mut self) -> u64 {
        // Never a number that an earlier page used.
        let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |time| time.as_millis() as u64);
        self.asked = now.max(self.asked + 1);
        self.asked
    }
}
impl Drop for Page {
    fn drop(&mut self) {
        if self.watching {
            self.watch(0);
        }
    }
}

pub(super) fn saved_label(key: &str) -> Option<&'static str> {
    Some(match key {
        FROM | TO => "Chat You Read",
        SEND | SEND_TO => "Chat You Send",
        REMEMBER => "Remember Translations",
        LINES => "Notes in Chat",
        ORIGINAL => "Include the Original Text",
        _ => return LIMITS.iter().find(|limit| limit.0 == key).map(|limit| limit.2),
    })
}
pub(super) fn focus_keys() -> impl Iterator<Item = String> {
    BOXES.into_iter().chain(LIMITS.iter().map(|limit| limit.1)).chain([ORIGINAL]).map(str::to_owned)
}
pub(super) fn is_box(module: &str, key: &str) -> bool {
    module == ID && key.starts_with("ai.")
}
/// Keys of services are hidden while they are typed.
pub(super) fn is_secret(key: &str) -> bool {
    matches!(key, KEY | OWN_KEY)
}
/// A setting by its name, or by the names of its group and itself.
pub(super) fn field<'a>(data: &'a Value, key: &str) -> Option<&'a Value> {
    match key.split_once('.') {
        Some((group, name)) => data.get(group)?.get(name),
        None => data.get(key),
    }
}
fn limit_of(key: &str) -> Option<&'static Limit> {
    LIMITS.iter().find(|limit| limit.1 == key)
}
fn number(limit: &Limit, raw: &str) -> Result<Value, String> {
    let raw = raw.trim().trim_end_matches('%').trim_end().replace(',', "");
    let whole = |least: u64, most: u64, help: &str| {
        raw.parse::<u64>().ok().filter(|n| (least..=most).contains(n)).ok_or_else(|| help.to_owned())
    };
    Ok(match limit.0 {
        PERCENT => json!(whole(1, 100, "Type a number from 1 to 100.")? as f64 / 100.),
        "cache.autoSaveInterval" => json!(whole(0, 1440, "Type minutes from 0 to 1440.")?),
        _ => json!(whole(1, u32::MAX.into(), "Type a whole number above 0.")?),
    })
}
pub(super) fn validate(key: &str, raw: &str) -> Result<(), String> {
    limit_of(key).map_or(Ok(()), |limit| number(limit, raw).map(drop))
}
fn languages(key: &str) -> impl Iterator<Item = (&'static str, &'static str)> {
    let auto = (key == FROM).then_some((AUTO, "Automatic"));
    auto.into_iter().chain(LANGUAGES.iter().copied())
}
fn language(code: &str) -> &str {
    languages(FROM).find(|(known, _)| *known == code).map_or(code, |(_, name)| name)
}
fn thinks(mode: &str) -> String {
    match mode {
        "default" => "Automatic".into(),
        "xhigh" => "Very High".into(),
        "max" => "Maximum".into(),
        _ => label(mode),
    }
}
/// Some models have very long names.
fn short(name: &str) -> String {
    match name.char_indices().nth(40) {
        Some((end, _)) => format!("{}...", &name[..end]),
        None => name.into(),
    }
}
fn seen(count: u64) -> String {
    match count {
        0 => "Off".into(),
        1 => "Last message".into(),
        _ => format!("Last {}", grouped(count)),
    }
}
fn grouped(count: u64) -> String {
    let digits = count.to_string();
    let mut text = String::new();
    for (at, digit) in digits.chars().enumerate() {
        if at > 0 && (digits.len() - at) % 3 == 0 {
            text.push(',');
        }
        text.push(digit);
    }
    text
}
fn channel_name(key: &str) -> String {
    let rest = |start: &str| key.strip_prefix(start);
    if let Some(name) = rest("whisper_") {
        return format!("Whisper: {name}");
    }
    if let Some(number) = rest("private_") {
        return format!("Private ({number})");
    }
    match rest("chat_") {
        Some("0") => "Say".into(),
        Some("1") => "Party".into(),
        Some("2") => "Guild".into(),
        Some("4") => "Trade".into(),
        Some("27") => "Global".into(),
        Some("32") => "Raid".into(),
        Some(number) => format!("Channel {number}"),
        None => key.into(),
    }
}
/// "Google", or the name of an added service.
fn title(service: &Service) -> String {
    service.title().to_owned()
}
fn way_title(way: Way) -> &'static str {
    match way {
        Way::Receive => "Chat You Read",
        Way::Send => "Chat You Send",
        Way::Fallback => "Backup",
    }
}
fn ago(time: u64) -> String {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |time| time.as_millis() as u64);
    match now.saturating_sub(time) / 60_000 {
        0 => "just now".into(),
        minutes @ 1..60 => format!("{minutes} min ago"),
        minutes => format!("{} h ago", minutes / 60),
    }
}

impl SettingsWindow {
    #[cfg(feature = "ui-verify")]
    pub(crate) fn preview_translate_ai(&mut self, state: &str, cx: &mut Context<Self>) {
        // "tab" or "tab/what is open"
        let (tab, open) = state.split_once('/').unwrap_or((state, ""));
        self.ai.tab = Tab::ALL.iter().find(|(_, name)| name.to_lowercase().ends_with(tab)).map_or(Tab::Chat, |tab| tab.0);
        self.ai.menu = match open {
            "language" => Some(Menu::Language(TO)),
            "service" => Some(Menu::Service(Way::Receive)),
            "seen" => Some(Menu::Seen(Way::Receive)),
            _ => None,
        };
        self.ai.new.preset = (open == "new").then_some(0);
        self.ai.own = services::custom(&self.data).first().map(|service| service.name.clone()).filter(|_| open == "own");
        self.ai.fine = open == "fine";
        if open == "game" {
            let desk = Desk::new(ID, 1, Arc::new(|| {}));
            self.preview_translate_ai_game(desk, cx);
        }
        cx.notify();
    }
    #[cfg(feature = "ui-verify")]
    fn preview_translate_ai_game(&mut self, desk: Arc<Desk>, cx: &mut Context<Self>) {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |time| time.as_millis() as u64);
        let page = &mut self.ai;
        (page.preview, page.watching, page.desk) = (true, true, Some(desk));
        page.shown = Some(Arc::new(json!({
            "log": false,
            "cache": {"size":1234,"most":20000,"hits":30,"misses":90,"saves":2,"added":60,"changed":true},
            "receive": {"model":"Google","first":{"model":"openai","error":"Rate limit exceeded"},"error":""},
            "send": {"model":"Google","error":"Network timeout"},
            "context": {"channels":[{"key":"chat_2","count":25},{"key":"whisper_Bob","count":1}],"channel":null,"page":1,"pages":2,"total":26,"items":[
                {"channel":"whisper_Bob","name":"Bob","message":"Wo bist du?","original":null,"own":false,"time":now},
                {"channel":"chat_2","name":"Me","message":"Ich komme gleich","original":"I am coming","own":true,"time":now - 200_000},
            ]},
            "kept": 26,
            "answer": null,
        })));
        cx.notify();
    }
    /// What the running mod shows, and its answers.
    pub(super) fn ai_refresh(&mut self, cx: &mut Context<Self>) {
        if self.id != ID {
            return;
        }
        #[cfg(feature = "ui-verify")]
        if self.ai.preview {
            return;
        }
        let Ok(desk) = self.controller.lock().map(|c| c.translate_ai_desk().0) else { return };
        let same = match (&desk, &self.ai.desk) {
            (Some(new), Some(old)) => Arc::ptr_eq(new, old),
            (None, None) => true,
            _ => false,
        };
        if !same {
            self.ai.desk = desk;
            self.ai.shown = None;
            self.ai.channel = None;
            if self.ai.watching {
                self.ai.watch(1);
            }
            // The game that had the question may be gone.
            self.ai_ask(None, cx);
            cx.notify();
        }
        let Some(view) = self.ai.desk.as_ref().map(|desk| desk.view()) else { return };
        if self.ai.shown.as_ref().is_some_and(|shown| Arc::ptr_eq(shown, &view)) {
            return;
        }
        if self.ai.waits && view["answer"]["n"] == self.ai.asked {
            self.ai.waits = false;
            self.ai.answer = view["answer"].clone();
        }
        self.ai.shown = Some(view);
        cx.notify();
    }
    /// Asks what is remembered: the mod while a game runs, else its file.
    fn ai_ask(&mut self, order: Option<Value>, cx: &mut Context<Self>) {
        let n = self.ai.next();
        self.ai.answer = Value::Null;
        self.ai.waits = order.is_some();
        if let Some(desk) = &self.ai.desk {
            if let Some(mut order) = order {
                order["n"] = n.into();
                desk.send(order);
            }
            return;
        }
        let Ok(file) = self.controller.lock().map(|c| c.translate_ai_desk().1) else { return };
        let read = cx.background_spawn(async move {
            let cache = Cache::open(&file);
            let answer = order.and_then(|order| cache.order(&order)).unwrap_or_default();
            (cache.stats(), answer)
        });
        cx.spawn(async move |view, cx| {
            let (stats, answer) = read.await;
            let _ = view.update(cx, |view, cx| {
                if view.ai.asked == n {
                    view.ai.waits = false;
                    view.ai.stats = stats;
                    view.ai.answer = answer;
                    cx.notify();
                }
            });
        })
        .detach();
    }
    fn ai_save(
        &mut self,
        key: &str,
        label: &str,
        change: impl FnOnce(&mut Value) -> Result<(), Refused>,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(data) = self.save(key, label, |c| c.edit_translate_ai(label, change), cx) else { return false };
        self.data = data;
        true
    }
    pub(super) fn ai_commit(&mut self, key: &str, raw: &str, cx: &mut Context<Self>) -> bool {
        let text = raw.trim().to_owned();
        let own = self.ai.own.clone().unwrap_or_default();
        match key {
            NAME => self.ai.new.name = text,
            ADDRESS => self.ai.new.address = text,
            KEY if text.is_empty() => {}
            KEY => self.ai.new.key = text,
            FIND_MODEL => self.ai.find_model = text,
            FIND => {
                self.ai.find = text.clone();
                self.ai.forget = None;
                if text.is_empty() {
                    self.ai.answer = Value::Null;
                } else {
                    self.ai_ask(Some(json!({"cache":"search","text":text})), cx);
                }
            }
            // Left as it was.
            OWN_ADDRESS | OWN_KEY | OWN_MODEL if text.is_empty() => {}
            OWN_ADDRESS => {
                self.ai_changed(&own);
                return self.ai_save(key, "Address", |data| services::update(data, &own, Some(&text), None), cx);
            }
            OWN_KEY => {
                self.ai_changed(&own);
                return self.ai_save(key, "Key", |data| services::update(data, &own, None, Some(&text)), cx);
            }
            OWN_MODEL => return self.ai_save(key, "Model", |data| services::add_model(data, &own, &text), cx),
            _ => {
                let Some(limit) = limit_of(key) else { return true };
                return match number(limit, raw) {
                    Ok(value) => self.ai_save(key, limit.2, |data| options::set(data, limit.0, value), cx),
                    Err(message) => self.refuse(key, message, cx),
                };
            }
        }
        true
    }
    pub(super) fn ai_find_model(&mut self, text: &str, cx: &mut Context<Self>) {
        self.ai.find_model = text.trim().into();
        cx.notify();
    }
    /// Earlier tests say nothing about a service that changed.
    fn ai_changed(&mut self, name: &str) {
        self.ai.tests.clear();
        self.ai.models.remove(name);
    }

    fn ai_test(&mut self, key: String, service: translate::Service, target: String, cx: &mut Context<Self>) {
        let n = self.ai.next();
        self.ai.tests.insert(key.clone(), Answer::Waiting(n));
        let work = cx.background_spawn(async move { now::test(&service, &target) });
        cx.spawn(async move |view, cx| {
            let answer = match work.await {
                Ok((text, time)) => Answer::Good((text, time.as_millis())),
                Err(failure) => Answer::Bad(failure.reason("en")),
            };
            let _ = view.update(cx, |view, cx| {
                if matches!(view.ai.tests.get(&key), Some(Answer::Waiting(asked)) if *asked == n) {
                    view.ai.tests.insert(key, answer);
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }
    fn ai_models(&mut self, name: String, cx: &mut Context<Self>) {
        let Some(service) = services::find(&self.data, &name) else { return };
        let n = self.ai.next();
        self.ai.models.insert(name.clone(), Answer::Waiting(n));
        let work = cx.background_spawn(async move { now::models(&service) });
        cx.spawn(async move |view, cx| {
            let answer = match work.await {
                Ok(models) => Answer::Good(models),
                Err(failure) => Answer::Bad(failure.reason("en")),
            };
            let _ = view.update(cx, |view, cx| {
                if matches!(view.ai.models.get(&name), Some(Answer::Waiting(asked)) if *asked == n) {
                    view.ai.models.insert(name, answer);
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }
    /// The language that a test translates to.
    fn ai_target(&self, way: Way) -> String {
        let text = |key: &str| self.data[key].as_str().unwrap_or_default().to_owned();
        let send = text(SEND_TO);
        if way == Way::Send && send != AUTO && !send.is_empty() { send } else { text(TO) }
    }

    fn ai_row(&self) -> gpui::Div {
        div().flex().flex_wrap().items_center().gap_x(px(22.)).gap_y(px(8.))
    }
    fn ai_bold(&self, text: impl Into<SharedString>) -> gpui::Div {
        div().min_w_0().text_sm().font_weight(FontWeight::MEDIUM).child(text.into())
    }
    fn ai_bad(&self, text: impl Into<SharedString>) -> gpui::Div {
        div().text_xs().text_color(rgb(self.colors.error())).child(text.into())
    }
    fn ai_menu_button(&self, title: &'static str, menu: Menu, shown: String, cx: &mut Context<Self>) -> gpui::Div {
        let open = self.ai.menu == Some(menu);
        div().flex().items_center().gap(px(9.)).child(div().text_sm().child(title)).child(
            self.push_button(
                menu.key(),
                short(&shown),
                open,
                false,
                move |view, _| view.ai.menu = (view.ai.menu != Some(menu)).then_some(menu),
                cx,
            )
            .min_w(px(130.))
            .justify_between()
            .child(div().text_size(px(10.)).child(if open { "▲" } else { "▼" })),
        )
    }
    fn ai_language_button(&self, title: &'static str, key: &'static str, cx: &mut Context<Self>) -> gpui::Div {
        let shown = language(self.data[key].as_str().unwrap_or_default()).to_owned();
        self.ai_menu_button(title, Menu::Language(key), shown, cx)
    }
    fn ai_language_list(&self, keys: &[&'static str], cx: &mut Context<Self>) -> Option<gpui::Div> {
        let Some(Menu::Language(key)) = self.ai.menu.filter(|menu| matches!(menu, Menu::Language(key) if keys.contains(key))) else {
            return None;
        };
        let mut list = self.fps_wrap();
        for (code, name) in languages(key) {
            let pick = move |view: &mut Self, cx: &mut Context<Self>| {
                if view.persist(key, code.into(), cx) {
                    view.ai.menu = None;
                }
            };
            list = list.child(self.push_button(format!("{key}.{code}"), name.into(), self.data[key] == code, false, pick, cx));
        }
        Some(
            div().flex().flex_col().gap(px(7.)).child(list).when(key != FROM, |list| {
                list.child(self.fps_small("Some languages may not show correctly in game."))
            }),
        )
    }
    fn ai_choose(&mut self, way: Way, service: &str, model: &str, cx: &mut Context<Self>) {
        let key = format!("ai.{}", way.key());
        if self.ai_save(&key, way_title(way), |data| services::choose(data, way, service, model), cx) {
            self.ai.tests.remove(way.key());
            self.ai.menu = None;
        }
    }
    /// Who translates: the service, and what can be set for it.
    fn ai_who(&self, way: Way, cx: &mut Context<Self>) -> gpui::Div {
        let Pick { service, model } = services::pick(&self.data, way);
        let mine = |menu: Menu| self.ai.menu == Some(menu);
        let opened = [Menu::Service, Menu::Model, Menu::Thinking, Menu::Seen].iter().any(|menu| mine(menu(way)));
        let mut row = self.ai_row().child(self.ai_menu_button("Translated by", Menu::Service(way), title(&service), cx));
        let mut lists = div().flex().flex_col().gap(px(7.));
        if mine(Menu::Service(way)) {
            let mut all = services::all(&self.data);
            all.sort_by_key(|service| !service.built_in);
            for (name, ai) in [("Translation sites: fast", false), ("AI: slower, but understands chat better", true)] {
                let mut list = self.fps_wrap();
                for choice in all.iter().filter(|choice| choice.provider.is_ai() == ai) {
                    let name = choice.name.clone();
                    list = list.child(self.push_button(
                        format!("ai.{}.service.{name}", way.key()),
                        title(choice),
                        name == service.name,
                        false,
                        move |view, cx| view.ai_choose(way, &name, "", cx),
                        cx,
                    ));
                }
                lists = lists.child(self.fps_small(name)).child(list);
            }
            lists = lists.child(self.fps_small("Have a key for OpenAI, Gemini, DeepSeek or DeepL? Add it in \"Your Services\" and it shows up here."));
        }
        let no_model = service.provider.has_models() && model.is_empty();
        if service.provider.has_models() && !no_model {
            row = row.child(self.ai_menu_button("Model", Menu::Model(way), model.clone(), cx));
            if mine(Menu::Model(way)) {
                let mut list = self.fps_wrap();
                for choice in &service.models {
                    let (name, picked) = (service.name.clone(), choice.clone());
                    list = list.child(self.push_button(
                        format!("ai.{}.model.{choice}", way.key()),
                        choice.clone(),
                        *choice == model,
                        false,
                        move |view, cx| view.ai_choose(way, &name, &picked, cx),
                        cx,
                    ));
                }
                lists = lists.child(list);
            }
        }
        let saved = self.data["thinking"][way.thinking_key()].as_str().unwrap_or(thinking::DEFAULT);
        let choice = thinking::choice(&service, &model, saved);
        if choice.options.len() > 1 {
            row = row.child(self.ai_menu_button("Thinks First", Menu::Thinking(way), thinks(&choice.mode), cx));
            if mine(Menu::Thinking(way)) {
                let mut list = self.fps_wrap();
                for mode in choice.options.clone() {
                    let press = {
                        let mode = mode.clone();
                        move |view: &mut Self, cx: &mut Context<Self>| {
                            let (key, field) = (format!("ai.{}", way.key()), format!("thinking.{}", way.thinking_key()));
                            if view.ai_save(&key, way_title(way), |data| options::set(data, &field, mode.clone().into()), cx) {
                                view.ai.tests.remove(way.key());
                                view.ai.menu = None;
                            }
                        }
                    };
                    list = list.child(self.push_button(
                        format!("ai.{}.thinking.{mode}", way.key()),
                        thinks(&mode),
                        mode == choice.mode,
                        false,
                        press,
                        cx,
                    ));
                }
                lists = lists.child(self.fps_small("More thinking can translate better, but takes longer.")).child(list);
            }
        }
        if let Some((field, _)) = way.context_keys().filter(|_| service.provider.reads_context()) {
            let now = toolbox_native::translate_ai::context::count(&self.data["context"][field]) as u64;
            row = row.child(self.ai_menu_button("Looks at Earlier Chat", Menu::Seen(way), seen(now), cx));
            if mine(Menu::Seen(way)) {
                let mut list = self.fps_wrap();
                for count in SEEN {
                    let press = move |view: &mut Self, cx: &mut Context<Self>| {
                        let key = format!("ai.{}", way.key());
                        if view.ai_save(&key, way_title(way), |data| options::set(data, &format!("context.{field}"), count.into()), cx) {
                            view.ai.menu = None;
                        }
                    };
                    list = list.child(self.push_button(format!("ai.{}.seen.{count}", way.key()), seen(count), count == now, false, press, cx));
                }
                lists = lists
                    .child(self.fps_small("Knowing what was said before helps it translate short messages. More of it is slower, and costs more if you pay for the service."))
                    .child(list);
            }
        }
        let target = self.ai_target(way);
        let test = {
            let service = translate::Service::of(&self.data, way);
            move |view: &mut Self, cx: &mut Context<Self>| view.ai_test(way.key().into(), service.clone(), target.clone(), cx)
        };
        row = row.child(self.ai_test_button(way.key(), no_model, test, cx));
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(row)
            .when(opened, |who| who.child(lists))
            .when(no_model, |who| {
                who.child(self.ai_bad(format!("{} has no model yet, so it can't translate. Add one in \"Your Services\".", title(&service))))
            })
            .children(self.ai_last(way))
            .children(self.pot_note(&format!("ai.{}", way.key()), cx))
    }
    fn ai_test_button(
        &self,
        key: &str,
        locked: bool,
        press: impl Fn(&mut Self, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let p = self.colors;
        let answer = self.ai.tests.get(key);
        let waits = matches!(answer, Some(Answer::Waiting(_)));
        let label = if waits { "Testing..." } else { "Test" };
        div()
            .flex()
            .items_center()
            .gap(px(9.))
            .child(self.push_button(format!("ai.test.{key}"), label.into(), false, waits || locked, press, cx))
            .children(match answer {
                Some(Answer::Good((text, time))) => Some(
                    div()
                        .debug_selector(|| format!("ai.works.{key}"))
                        .text_xs()
                        .text_color(rgb(p.accent))
                        .child(format!("Works: \"Hello\" became \"{text}\" in {:.1} seconds.", *time as f64 / 1000.)),
                ),
                Some(Answer::Bad(why)) => {
                    Some(self.ai_bad(format!("Doesn't work right now: {why}.")).debug_selector(|| format!("ai.fails.{key}")))
                }
                _ => None,
            })
    }
    /// How the last message in game went.
    fn ai_last(&self, way: Way) -> Option<gpui::Div> {
        let last = self.ai.live(way.key());
        let text = |value: &Value| value.as_str().filter(|text| !text.is_empty()).map(str::to_owned);
        if let Some(why) = text(&last["error"]) {
            return Some(self.ai_bad(format!("Last message in game: not translated. {why}.")));
        }
        let first = &last["first"];
        let why = text(&first["error"])?;
        let (who, other) = (text(&first["model"]).unwrap_or_default(), text(&last["model"]).unwrap_or_default());
        Some(self.fps_small(format!("Last message in game: {who} failed ({why}), so {other} did it.")))
    }

    fn ai_chat(&self, cx: &mut Context<Self>) -> Vec<gpui::AnyElement> {
        let sending = self.data[SEND] == true;
        vec![
            self.fps_card(
                "Chat You Read",
                "Messages from other players are shown in your language. Keep \"Automatic\" unless everyone you chat with uses the same language.",
            )
            .child(self.ai_row().child(self.ai_language_button("From", FROM, cx)).child(self.ai_language_button("To", TO, cx)))
            .children(self.ai_language_list(&[FROM, TO], cx))
            .children([FROM, TO].into_iter().filter_map(|key| self.pot_note(key, cx)))
            .child(self.ai_who(Way::Receive, cx))
            .into_any_element(),
            self.pot_card(sending)
                .gap(px(10.))
                .py(px(12.))
                .child(self.switch_row(
                    SEND,
                    "Chat You Send",
                    "What you type is translated before other players see it. If no service can do it, the message is not sent and you are told.",
                    sending,
                    cx,
                ))
                .child(self.ai_row().child(self.ai_language_button("To", SEND_TO, cx)))
                .children(self.ai_language_list(&[SEND_TO], cx))
                .children([SEND, SEND_TO].into_iter().filter_map(|key| self.pot_note(key, cx)))
                .child(self.ai_who(Way::Send, cx))
                .into_any_element(),
            self.fps_card("Backup", "Takes over by itself when the services above fail or take too long.")
                .child(self.ai_who(Way::Fallback, cx))
                .into_any_element(),
        ]
    }

    fn ai_services(&self, cx: &mut Context<Self>) -> Vec<gpui::AnyElement> {
        let mut cards = vec![];
        for service in services::custom(&self.data) {
            cards.push(self.ai_own(&service, cx));
        }
        cards.push(self.ai_new(cards.is_empty(), cx));
        cards
    }
    fn ai_own(&self, service: &Service, cx: &mut Context<Self>) -> gpui::AnyElement {
        let p = self.colors;
        let name = service.name.clone();
        let open = self.ai.own.as_ref() == Some(&name);
        let has_models = service.provider.has_models();
        let what = match (has_models, service.models.len()) {
            (false, _) => "DeepL".into(),
            (true, 0) => "AI, no model yet".into(),
            (true, n) => format!("AI, {}", count_label(n, "model", "models")),
        };
        let toggle = {
            let name = name.clone();
            move |view: &mut Self, _: &mut Context<Self>| {
                view.ai.own = (view.ai.own.as_ref() != Some(&name)).then(|| name.clone());
                view.ai.find_model.clear();
                view.ai.forget = None;
            }
        };
        let mut card = self.pot_card(open).gap(px(10.)).py(px(12.)).child(
            div()
                .flex()
                .items_center()
                .gap(px(10.))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(div().truncate().text_size(px(16.)).font_weight(FontWeight::SEMIBOLD).child(name.clone()))
                        .child(self.fps_small(what)),
                )
                .child(self.push_button(format!("ai.own.{name}"), if open { "Done" } else { "Change" }.into(), open, false, toggle, cx)),
        );
        let mut uses = self.ai_row().gap_x(px(7.)).child(div().text_sm().child("Use it for"));
        for way in Way::ALL {
            let on = services::pick(&self.data, way).service.name == name;
            let press = {
                let name = name.clone();
                move |view: &mut Self, cx: &mut Context<Self>| {
                    view.ai_choose(way, if on { services::GOOGLE } else { &name }, "", cx);
                }
            };
            uses = uses.child(self.push_button(format!("ai.use.{}.{name}", way.key()), way_title(way).into(), on, false, press, cx));
        }
        let test = {
            let model = service.models.first().cloned().unwrap_or_default();
            let service = translate::Service { pick: Pick { service: service.clone(), model }, thinking: thinking::DEFAULT.into() };
            let (key, target) = (format!("own.{name}"), self.ai_target(Way::Receive));
            move |view: &mut Self, cx: &mut Context<Self>| view.ai_test(key.clone(), service.clone(), target.clone(), cx)
        };
        let no_model = has_models && service.models.is_empty();
        card = card.child(uses.child(self.ai_test_button(&format!("own.{name}"), no_model, test, cx)));
        if !open {
            return card
                .when(no_model, |card| card.child(self.ai_bad("Pick a model for it first: press \"Change\".")))
                .children([Way::Receive, Way::Send, Way::Fallback].into_iter().find_map(|way| self.pot_note(&format!("ai.{}", way.key()), cx)))
                .into_any_element();
        }
        if has_models {
            card = card.child(self.ai_own_models(service, cx));
        }
        let line = |title: &'static str| div().flex().items_center().gap(px(9.)).child(div().w(px(70.)).text_sm().child(title));
        card = card
            .child(
                line("Key")
                    .child(self.pot_box(OWN_KEY.into(), String::new(), "Paste a new key", 300., false, cx))
                    .child(self.fps_small(format!("Now: {}", services::masked(&service.key)))),
            )
            .child(line("Address").child(self.pot_box(OWN_ADDRESS.into(), service.url.clone(), "https://", 460., false, cx)))
            .children(self.pot_note("ai.own.", cx));
        let forget = Forget::Service(name.clone());
        card = if self.ai.forget.as_ref() == Some(&forget) {
            let used: Vec<_> = Way::ALL.into_iter().filter(|way| services::pick(&self.data, *way).service.name == name).map(way_title).collect();
            let mut why = format!("Remove \"{name}\"? Its key and models are forgotten.");
            if !used.is_empty() {
                why += &format!(" Google takes over: {}.", used.join(", "));
            }
            card.child(self.ai_sure(why, "Remove", cx))
        } else {
            let press = move |view: &mut Self, _: &mut Context<Self>| view.ai.forget = Some(forget.clone());
            card.child(div().flex().child(self.push_button("ai.own.remove".into(), "Remove This Service".into(), false, false, press, cx)))
        };
        card.border_color(tint(p.accent, 0x86)).into_any_element()
    }
    fn ai_own_models(&self, service: &Service, cx: &mut Context<Self>) -> gpui::Div {
        let name = service.name.clone();
        let fetched = self.ai.models.get(&name);
        let waits = matches!(fetched, Some(Answer::Waiting(_)));
        let mut mine = self.fps_wrap();
        for model in &service.models {
            mine = mine.child(self.ai_model_button(&name, model, true, cx));
        }
        let get = {
            let name = name.clone();
            move |view: &mut Self, cx: &mut Context<Self>| view.ai_models(name.clone(), cx)
        };
        let part = div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(self.ai_bold("Models"))
            .child(if service.models.is_empty() {
                self.fps_small("A service can have many AI models. Press \"Show All Models\" and pick one. Small, fast ones work best for chat.")
            } else {
                self.fps_small("The first one is used unless you pick another in \"Chat\". Click one to take it off.")
            })
            .child(mine)
            .child(
                self.ai_row()
                    .gap_x(px(9.))
                    .child(self.push_button(
                        "ai.own.get".into(),
                        if waits { "Loading..." } else { "Show All Models" }.into(),
                        false,
                        waits,
                        get,
                        cx,
                    ))
                    .child(self.pot_box(OWN_MODEL.into(), String::new(), "Or type a model's name", 260., false, cx)),
            );
        match fetched {
            Some(Answer::Bad(why)) => part.child(self.ai_bad(format!("The models could not be loaded: {why}. You can still type a name."))),
            Some(Answer::Good(all)) => {
                let find = self.ai.find_model.to_lowercase();
                let fits: Vec<_> = all.iter().filter(|model| model.to_lowercase().contains(&find)).collect();
                let mut list = self.fps_wrap();
                for model in fits.iter().take(MODELS) {
                    list = list.child(self.ai_model_button(&name, model, service.models.contains(model), cx));
                }
                let count = match fits.len() {
                    0 if all.is_empty() => "This service lists no models. Type a name instead.".into(),
                    0 => "No model has that in its name.".into(),
                    n if n > MODELS => format!("{MODELS} of {n} are shown. Type a part of the name to find others."),
                    n => format!("{} to pick from.", count_label(n, "model", "models")),
                };
                part.child(self.pot_box(FIND_MODEL.into(), self.ai.find_model.clone(), "Find a model", 260., false, cx))
                    .child(self.fps_small(count))
                    .child(list)
            }
            _ => part,
        }
    }
    /// A model that is put on or taken off the list of a service.
    fn ai_model_button(&self, service: &str, model: &str, on: bool, cx: &mut Context<Self>) -> gpui::Stateful<gpui::Div> {
        let (service, name) = (service.to_owned(), model.to_owned());
        let press = move |view: &mut Self, cx: &mut Context<Self>| {
            view.ai.tests.clear();
            let change = |data: &mut Value| match on {
                true => services::remove_model(data, &service, &name),
                false => services::add_model(data, &service, &name),
            };
            view.ai_save(OWN_MODEL, "Models", change, cx);
        };
        self.push_button(format!("ai.model.{model}"), model.into(), on, false, press, cx)
    }
    fn ai_new(&self, first: bool, cx: &mut Context<Self>) -> gpui::AnyElement {
        let mut presets = self.fps_wrap();
        for (at, preset) in PRESETS.iter().enumerate() {
            let press = move |view: &mut Self, cx: &mut Context<Self>| {
                let open = view.ai.new.preset != Some(at);
                view.ai.new = New {
                    preset: open.then_some(at),
                    name: free_name(&view.data, preset.name),
                    address: preset.address.into(),
                    key: std::mem::take(&mut view.ai.new.key),
                };
                view.error = None;
                cx.notify();
            };
            presets = presets.child(self.push_button(
                format!("ai.new.{}", preset.label),
                preset.label.into(),
                self.ai.new.preset == Some(at),
                false,
                press,
                cx,
            ));
        }
        let card = self
            .fps_card(
                if first { "Add Your Own Service" } else { "Add Another Service" },
                "You don't need this: the free ones work without it. But if you have a key for one of these, it can translate your chat too. Which one is it?",
            )
            .child(presets);
        let Some(preset) = self.ai.new.preset.map(|at| &PRESETS[at]) else { return card.into_any_element() };
        let new = &self.ai.new;
        let line = |title: &'static str| div().flex().items_center().gap(px(9.)).child(div().w(px(70.)).text_sm().child(title));
        let custom = preset.address.is_empty();
        let ready = !new.name.is_empty() && !new.address.is_empty() && !new.key.is_empty();
        card.when(custom, |card| {
            card.child(line("Address").child(self.pot_box(ADDRESS.into(), new.address.clone(), "https://...", 460., false, cx)))
                .child(self.fps_small("It must work like OpenAI. The address usually ends in /v1."))
        })
        .child(line("Key").child(self.pot_box(KEY.into(), services::masked(&new.key), "Paste your key here", 460., false, cx)))
        .child(line("Name").child(self.pot_box(NAME.into(), new.name.clone(), "Any name you like", 260., false, cx)))
        .child(self.fps_small("Your key is saved on this PC only, and is sent only to this service. Many services charge for each message."))
        .child(div().flex().child(self.push_button("ai.add".into(), "Add".into(), ready, !ready, |view, cx| view.ai_add(cx), cx)))
        .children(self.pot_note("ai.new.", cx))
        .into_any_element()
    }
    fn ai_add(&mut self, cx: &mut Context<Self>) {
        let Some(preset) = self.ai.new.preset.map(|at| &PRESETS[at]) else { return };
        let new = std::mem::take(&mut self.ai.new);
        let mut added = String::new();
        let change = |data: &mut Value| {
            added = services::add(data, &new.name, &new.address, &new.key, preset.provider)?;
            Ok(())
        };
        if !self.ai_save(NAME, "New Service", change, cx) {
            self.ai.new = new;
            return;
        }
        self.ai_changed(&added);
        self.ai.find_model.clear();
        self.ai.own = Some(added.clone());
        if preset.provider.has_models() {
            self.ai_models(added, cx);
        }
    }

    /// Asks once more before something is gone.
    fn ai_sure(&self, question: String, yes: &'static str, cx: &mut Context<Self>) -> gpui::Div {
        self.ai_row()
            .gap_x(px(9.))
            .child(self.ai_bold(question))
            .child(self.push_button("ai.sure".into(), yes.into(), true, false, |view, cx| view.ai_forget(cx), cx))
            .child(self.push_button("ai.keep".into(), "Keep".into(), false, false, |view, _| view.ai.forget = None, cx))
    }
    fn ai_forget(&mut self, cx: &mut Context<Self>) {
        match self.ai.forget.take() {
            Some(Forget::Service(name)) => {
                if self.ai_save(OWN_KEY, "Service Removed", |data| services::remove(data, &name), cx) {
                    self.ai_changed(&name);
                    self.ai.own = None;
                }
            }
            Some(Forget::Memory(by, text)) => {
                self.ai.find.clear();
                self.ai.languages = false;
                self.ai_ask(Some(json!({"cache":"forget","by":by,"text":text})), cx);
            }
            Some(Forget::Messages(channel)) => {
                if let Some(desk) = &self.ai.desk {
                    desk.send(json!({"forget":true,"channel":channel}));
                }
                self.ai.channel = None;
                self.ai.watch(1);
            }
            None => {}
        }
    }
    fn ai_memory(&self, cx: &mut Context<Self>) -> Vec<gpui::AnyElement> {
        vec![self.ai_remember(cx), self.ai_earlier(cx)]
    }
    fn ai_remember(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let on = self.data[REMEMBER] == true;
        let game = self.ai.desk.is_some();
        let stats = if game { self.ai.live("cache") } else { &self.ai.stats };
        let count = |key: &str| stats[key].as_u64().unwrap_or_default();
        let most = self.data["cache"]["maxSize"].as_u64().unwrap_or_default();
        let mut now = format!("{} of {} remembered.", grouped(count("size")), grouped(most));
        let asked = count("hits") + count("misses");
        if game && asked > 0 {
            now += &format!(" In this game, {}% of messages were known already.", count("hits") * 100 / asked);
        }
        let ask = |order: Forget| move |view: &mut Self, _: &mut Context<Self>| view.ai.forget = Some(order.clone());
        let mut tools = self
            .ai_row()
            .gap_x(px(9.))
            .child(self.pot_box(FIND.into(), self.ai.find.clone(), "Find a message", 260., false, cx));
        if !self.ai.find.is_empty() {
            let forget = Forget::Memory("text", self.ai.find.clone());
            tools = tools.child(self.push_button("ai.forget.text".into(), "Forget These".into(), false, false, ask(forget), cx));
        }
        tools = tools
            .child(self.push_button(
                "ai.forget.languages".into(),
                "Forget a Language".into(),
                self.ai.languages,
                false,
                |view, _| view.ai.languages = !view.ai.languages,
                cx,
            ))
            .child(self.push_button("ai.forget.all".into(), "Forget Everything".into(), false, false, ask(Forget::Memory("all", String::new())), cx));
        if game {
            let save = |view: &mut Self, cx: &mut Context<Self>| view.ai_ask(Some(json!({"cache":"save"})), cx);
            let changed = stats["changed"] == true;
            tools = tools.child(self.push_button("ai.memory.save".into(), if changed { "Save Now" } else { "Saved" }.into(), false, !changed, save, cx));
        }
        let mut card = self
            .pot_card(on)
            .gap(px(10.))
            .py(px(12.))
            .child(self.switch_row(
                REMEMBER,
                "Remember Translations",
                "The same message is not translated twice. It shows at once, and costs nothing if you pay for a service.",
                on,
                cx,
            ))
            .children(self.pot_note(REMEMBER, cx))
            .child(self.fps_small(now))
            .child(tools)
            .children(self.pot_note(FIND, cx));
        if self.ai.languages {
            for (title, by) in [("Translated to", "to"), ("Written in", "from")] {
                let mut list = self.fps_wrap();
                for (code, name) in LANGUAGES {
                    let forget = Forget::Memory(by, (*code).into());
                    let on = self.ai.forget.as_ref() == Some(&forget);
                    list = list.child(self.push_button(format!("ai.forget.{by}.{code}"), (*name).into(), on, false, ask(forget), cx));
                }
                card = card.child(self.fps_small(title)).child(list);
            }
        }
        if let Some(Forget::Memory(by, text)) = &self.ai.forget {
            let what = match *by {
                "text" => format!("Forget every translation with \"{text}\" in it?"),
                "to" => format!("Forget everything translated to {}?", language(text)),
                "from" => format!("Forget everything written in {}?", language(text)),
                _ => "Forget every translation?".into(),
            };
            card = card.child(self.ai_sure(what, "Forget", cx));
        }
        let answer = &self.ai.answer;
        if self.ai.waits {
            card = card.child(self.fps_small("Looking..."));
        } else if let Some(error) = answer["error"].as_str() {
            card = card.child(self.ai_bad(format!("That did not work: {error}")));
        } else if let Some(count) = answer["forgot"].as_u64() {
            card = card.child(self.fps_small(format!("Forgot {}.", count_label(count as usize, "translation", "translations"))).debug_selector(|| "ai.forgot".into()));
        } else if let Some(found) = answer["found"].as_array().filter(|_| !self.ai.find.is_empty()) {
            card = card.child(self.fps_small(match found.len() {
                0 => "Nothing remembered has that in it.".into(),
                50 => "The newest 50 are shown.".into(),
                n => format!("Found {n}."),
            }));
            let text = |value: &Value| value.as_str().unwrap_or_default().to_owned();
            for (at, item) in found.iter().enumerate() {
                let (from, to) = (text(&item["from"]), text(&item["to"]));
                card = card.child(self.ai_pair(format!("ai.found.{at}"), &text(&item["text"]), &text(&item["result"]), format!("{} to {}", language(&from), language(&to))));
            }
        }
        card = card.child(div().flex().child(self.push_button(
            "ai.fine".into(),
            if self.ai.fine { "Hide Limits" } else { "Limits" }.into(),
            self.ai.fine,
            false,
            |view, _| view.ai.fine = !view.ai.fine,
            cx,
        )));
        if self.ai.fine {
            for limit in &LIMITS {
                card = card.child(self.ai_limit(limit, cx));
            }
        }
        card.into_any_element()
    }
    /// A message and what it became.
    fn ai_pair(&self, key: String, one: &str, other: &str, small: String) -> gpui::Div {
        let p = self.colors;
        div()
            .debug_selector(|| key)
            .flex()
            .items_center()
            .gap(px(12.))
            .py(px(4.))
            .border_t_1()
            .border_color(p.line())
            .text_sm()
            .child(div().flex_1().flex_basis(px(0.)).min_w_0().child(one.to_owned()))
            .child(div().flex_1().flex_basis(px(0.)).min_w_0().font_weight(FontWeight::MEDIUM).child(other.to_owned()))
            .child(self.fps_small(small).w(px(190.)).flex_shrink_0())
    }
    fn ai_limit(&self, limit: &'static Limit, cx: &mut Context<Self>) -> gpui::Div {
        let &(field, key, title, tip, choices) = limit;
        let now = self::field(&self.data, field).and_then(Value::as_f64).unwrap_or_default();
        let known = choices.iter().any(|(value, _)| *value == now);
        let mut row = self.fps_wrap().items_center();
        for &(value, label) in choices {
            let press = move |view: &mut Self, cx: &mut Context<Self>| {
                let value = if field == PERCENT { json!(value) } else { json!(value as u64) };
                view.ai_save(key, title, |data| options::set(data, field, value), cx);
            };
            row = row.child(self.push_button(format!("{field}.{value}"), label.into(), value == now, false, press, cx));
        }
        let shown = if field == PERCENT { (now * 100.).round() } else { now };
        let other = if known { String::new() } else { shown.to_string() };
        div()
            .flex()
            .flex_col()
            .gap(px(5.))
            .child(self.ai_bold(title))
            .child(self.fps_small(tip))
            .child(row.child(self.pot_box(key.into(), other, "Other", 90., false, cx)))
            .children(self.pot_note(key, cx))
    }
    fn ai_earlier(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let game = self.ai.desk.is_some();
        let kept = self.ai.live("kept").as_u64().unwrap_or_default();
        let watch = |view: &mut Self, _: &mut Context<Self>| {
            view.ai.channel = None;
            view.ai.forget = None;
            let page = u64::from(!view.ai.watching);
            view.ai.watch(page);
        };
        let mut card = self
            .fps_card(
                "Earlier Chat",
                "AI and DeepL can look at earlier messages to translate better. You set how many in \"Chat\". They are never saved, and are gone when you leave the game.",
            )
            .child(self.switch_row(
                ORIGINAL,
                "Include the Original Text",
                "Shows them your own messages in both languages, not just the translation.",
                self.data["context"]["includeOriginal"] == true,
                cx,
            ))
            .children(self.pot_note(ORIGINAL, cx));
        if !game {
            return card.child(self.fps_small("While you are in game, you can look at these messages here.")).into_any_element();
        }
        let label = if self.ai.watching { "Hide Messages".into() } else { format!("Show Messages ({})", grouped(kept)) };
        card = card.child(div().flex().child(self.push_button("ai.earlier".into(), label, self.ai.watching, false, watch, cx)));
        let page = self.ai.live("context");
        if !self.ai.watching || page.is_null() {
            return card.into_any_element();
        }
        let all = page["channels"].as_array().map(Vec::as_slice).unwrap_or_default();
        if all.is_empty() {
            return card.child(self.fps_small("No messages yet. They are kept once a service may look at earlier chat.")).into_any_element();
        }
        let mut channels = self.fps_wrap();
        let everything = [(None, "Everything".to_owned())];
        let named = all.iter().filter_map(|channel| {
            let key = channel["key"].as_str()?;
            Some((Some(key.to_owned()), format!("{} ({})", channel_name(key), channel["count"])))
        });
        for (key, label) in everything.into_iter().chain(named) {
            let press = {
                let key = key.clone();
                move |view: &mut Self, _: &mut Context<Self>| {
                    view.ai.channel = key.clone();
                    view.ai.forget = None;
                    view.ai.watch(1);
                }
            };
            let id = format!("ai.channel.{}", key.as_deref().unwrap_or("all"));
            channels = channels.child(self.push_button(id, label, page["channel"].as_str() == key.as_deref(), false, press, cx));
        }
        card = card.child(channels);
        for (at, item) in page["items"].as_array().into_iter().flatten().enumerate() {
            let text = |key: &str| item[key].as_str().unwrap_or_default();
            let name = match text("name") {
                _ if item["own"] == true => "You",
                "" => "Someone",
                name => name,
            };
            let small = format!("{name}, {}, {}", channel_name(text("channel")), ago(item["time"].as_u64().unwrap_or_default()));
            card = card.child(self.ai_pair(format!("ai.earlier.{at}"), if text("original").is_empty() { text("message") } else { text("original") }, if text("original").is_empty() { "" } else { text("message") }, small));
        }
        let (at, pages) = (page["page"].as_u64().unwrap_or(1), page["pages"].as_u64().unwrap_or(1));
        let mut row = self.ai_row().gap_x(px(9.));
        if pages > 1 {
            row = row
                .child(self.push_button("ai.newer".into(), "Newer".into(), false, at <= 1, move |view, _| view.ai.watch(at - 1), cx))
                .child(self.fps_small(format!("Page {at} of {pages}")))
                .child(self.push_button("ai.older".into(), "Older".into(), false, at >= pages, move |view, _| view.ai.watch(at + 1), cx));
        }
        let forget = Forget::Messages(self.ai.channel.clone());
        if self.ai.forget.as_ref() == Some(&forget) {
            let what = self.ai.channel.as_deref().map_or_else(|| "every message".into(), |key| format!("the messages of {}", channel_name(key)));
            row = row.child(self.ai_sure(format!("Forget {what}?"), "Forget", cx));
        } else {
            let press = move |view: &mut Self, _: &mut Context<Self>| view.ai.forget = Some(forget.clone());
            row = row.child(self.push_button("ai.earlier.forget".into(), "Forget These".into(), false, false, press, cx));
        }
        card.child(row).into_any_element()
    }

    fn ai_more(&self, cx: &mut Context<Self>) -> Vec<gpui::AnyElement> {
        let mut list = self.fps_wrap();
        for (code, name) in INTERFACE {
            let pick = move |view: &mut Self, cx: &mut Context<Self>| {
                view.persist(LINES, code.into(), cx);
            };
            list = list.child(self.push_button(format!("{LINES}.{code}"), name.into(), self.data[LINES] == code, false, pick, cx));
        }
        let game = self.ai.desk.is_some();
        let log = self.ai.live("log") == true;
        let press = move |view: &mut Self, _: &mut Context<Self>| {
            if let Some(desk) = &view.ai.desk {
                desk.send(json!({"log":!log}));
            }
        };
        let tip = if game {
            "Writes everything that is sent to a service, and its answers, to the Toolbox log. It turns off when you leave the game."
        } else {
            "Writes everything that is sent to a service, and its answers, to the Toolbox log. You can turn it on while you are in game."
        };
        vec![
            self.fps_card("Notes in Chat", "The language of the short notes that this mod writes in chat, like why a message was not translated.")
                .child(list)
                .children(self.pot_note(LINES, cx))
                .into_any_element(),
            self.pot_card(log)
                .py(px(12.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_4()
                        .child(self.pot_text("Find Out What Goes Wrong", tip))
                        .child(self.push_button("ai.log".into(), if log { "On" } else { "Off" }.into(), log, !game, press, cx)),
                )
                .into_any_element(),
            self.play_card("In the Toolbox chat channel, type \"tai\" to open this page. Everything is set here."),
        ]
    }

    pub(super) fn ai_tabs(&self, cx: &mut Context<Self>) -> gpui::Div {
        let mut tabs = div().flex().flex_wrap().flex_shrink_0().gap(px(6.));
        for (tab, label) in Tab::ALL {
            let open = move |view: &mut Self, cx: &mut Context<Self>| {
                if view.ai.watching {
                    view.ai.watch(0);
                }
                view.ai.tab = tab;
                view.ai.menu = None;
                view.ai.forget = None;
                view.ai.find.clear();
                view.error = None;
                if tab == Tab::Memory {
                    view.ai_ask(None, cx);
                }
            };
            tabs = tabs.child(self.push_button(format!("ai.tab.{tab:?}"), label.into(), self.ai.tab == tab, false, open, cx));
        }
        tabs
    }
    pub(super) fn ai_section(&self, on: bool, cx: &mut Context<Self>) -> Vec<gpui::AnyElement> {
        let mut cards = match self.ai.tab {
            Tab::Chat => self.ai_chat(cx),
            Tab::Services => self.ai_services(cx),
            Tab::Memory => self.ai_memory(cx),
            Tab::More => self.ai_more(cx),
        };
        if !on {
            cards.insert(0, self.mod_off("Translate Chat AI is off. Turn it on in My Mods."));
        }
        cards
    }
}
/// The name itself, or with a number behind it if it is taken.
fn free_name(data: &Value, name: &str) -> String {
    if name.is_empty() {
        return String::new();
    }
    let numbered = (2..).map(|n| format!("{name}-{n}"));
    std::iter::once(name.to_owned()).chain(numbered).find(|name| services::find(data, name).is_none()).unwrap_or_default()
}

#[cfg(test)]
#[path = "translate_ai/tests.rs"]
mod tests;
