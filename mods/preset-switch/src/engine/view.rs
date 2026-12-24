//! What the windows show, what the player does in them, and the keys.
use super::{
    hotkeys::Hotkeys,
    int, options,
    store::{self, Entry},
    svg,
    switch::{chosen_options, glyphs, servants, slots},
    transfer::{self, PARTS},
    Action, Current, Learned, Level, Mod, Preset, Source, Thing, View, Worn, GEAR, MOD_VERSION,
};
use anyhow::Result;
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    io::Write,
    path::{Path, PathBuf},
    sync::Arc,
};

const LOG_SIZE: u64 = 2 * 1024 * 1024;

/// The icon of a preset nobody chose one for goes by its name.
fn default_icon(name: &str) -> &'static str {
    let name = name.to_lowercase();
    let has = |words: &[&str]| words.iter().any(|word| name.contains(word));
    if has(&["tank", "танк", "def"]) {
        "shield"
    } else if has(&["dd", "дд", "dps", "дпс", "dmg"]) {
        "sword"
    } else {
        "star"
    }
}

impl Mod {
    fn items(&self, saved: &Value, worn: &BTreeMap<u32, Worn>) -> Vec<Thing> {
        slots(saved).into_iter().map(|(slot, item)| Thing {
            place: self.slot_name(slot),
            name: item["name"].as_str().filter(|name| !name.is_empty()).map_or_else(
                || self.fill("предмет {id}", &[("id", &int(&item["id"]).unwrap_or(0))]),
                str::to_owned,
            ),
            here: worn.get(&slot).is_some_and(|worn| item["dbid"] == worn.item.dbid.to_string()),
        }).collect()
    }
    fn shown(&self, entry: Entry, worn: &BTreeMap<u32, Worn>) -> Preset {
        let preset = &entry.preset;
        let matches = self.matches(preset, worn);
        let word = |key: &str| preset[key].as_str().unwrap_or("").to_owned();
        let mut missing = Vec::new();
        if let (true, Some(page)) = (store::part_on(preset, "talents"), int(&preset["epPreset"])) {
            if self.page_packet(page).is_none() {
                missing.push(self.fill("страница талантов {page}", &[("page", &(page + 1))]));
            }
        }
        if store::part_on(preset, "polish") {
            let unknown = chosen_options(&preset["polish"]).into_iter().filter(|(group, id)| self.polish_packet(*group, *id).is_none());
            missing.extend(unknown.map(|(_, id)| self.fill("улучшение {id}", &[("id", &id)])));
        }
        let servant = |servant: &Value| Thing {
            place: self.text(match int(&servant["type"]) {
                Some(0) => "питомец",
                Some(1) => "партнёр",
                _ => "помощник",
            }),
            name: servant["name"].as_str().filter(|name| !name.is_empty()).map_or_else(
                || self.fill("помощник {id}", &[("id", &int(&servant["id"]).unwrap_or(0))]),
                str::to_owned,
            ),
            here: self.is_out(&servant["dbid"]),
        };
        Preset {
            icon: Some(word("icon")).filter(|icon| !icon.is_empty()).unwrap_or_else(|| default_icon(&entry.name).into()),
            color: word("color"),
            hotkey: word("hotkey"),
            on_bar: preset["showOnBar"] != false,
            scope: entry.scope,
            unsaved: entry.unsaved,
            parts: PARTS.map(|part| store::part_on(preset, part)),
            matches,
            active: Self::is_active(entry.unsaved, &matches),
            equip: preset["equip"].is_object().then(|| self.items(&preset["equip"], worn)),
            costume: self.items(&preset["costume"], worn),
            servants: servants(&preset["servants"]).iter().map(servant).collect(),
            card_preset: int(&preset["cardPreset"]),
            talents: int(&preset["epPreset"]),
            crests: glyphs(&preset["crests"]).map(|crests| crests.len()),
            polish: preset["polish"].as_object().map(|polish| polish.len()),
            missing,
            characters: entry.characters,
            name: entry.name,
        }
    }
    pub(super) fn is_active(unsaved: bool, matches: &[Option<bool>; 7]) -> bool {
        !unsaved && !matches.contains(&Some(false)) && matches.contains(&Some(true))
    }
    /// How many skill options are on.
    pub(super) fn options_on(&self) -> Option<usize> {
        Some(self.state().polish.as_ref()?.values().filter(|option| **option != 0).count())
    }
    pub(super) fn learned(&self) -> Learned {
        let data = self.data();
        let learned = &data["learned"];
        let count = |key: &str| learned[key].as_object().map_or(0, |list| list.len());
        Learned {
            pages: count("epPages"),
            page_template: !learned["epTemplate"].is_null(),
            polish: count("polish"),
            polish_template: !learned["polishTemplate"].is_null(),
        }
    }
    /// Gives the windows a new view.
    pub(super) fn push(&self) {
        let worn = self.worn();
        let (card_preset, talents) = {
            let state = self.state();
            (state.card_preset, state.page)
        };
        let presets: Vec<_> = self.entries().into_iter().map(|entry| self.shown(entry, &worn)).collect();
        let crests = self.crests_on().map(|crests| crests.len());
        let polish = self.options_on();
        let (busy, report, taken_keys) = {
            let state = self.state();
            (state.busy.is_some(), state.report.clone(), state.taken_keys.clone())
        };
        let count = |slots: &[u32]| slots.iter().filter(|slot| worn.contains_key(slot)).count();
        let view = View {
            number: 0,
            character: self.me(),
            busy,
            in_combat: self.model.me.in_combat(),
            interacting: self.model.contract.active(),
            current: Current { equip: (!worn.is_empty()).then(|| count(&GEAR)), card_preset, talents, crests, polish },
            presets,
            report,
            learned: self.learned(),
            taken_keys,
        };
        self.bar_log(false, || {
            let active: Vec<_> = view.presets.iter().filter(|preset| preset.active).map(|preset| preset.name.as_str()).collect();
            let active = if active.is_empty() { "-".into() } else { active.join(",") };
            let report = view.report.as_ref().filter(|report| {
                std::mem::replace(&mut self.state().logged_report, report.number) != report.number
            });
            let report = report.map(|report| format!(" report=\"{}\"", report.text)).unwrap_or_default();
            format!("-> state #{}: active={active} busy={} inCombat={} builds={}{report}", self.stage.view().number + 1, view.busy, view.in_combat, view.presets.len())
        });
        self.stage.show(view);
    }

    // The windows.
    /// Whether there is an app that can show windows. Says so in chat if not.
    fn has_windows(&self) -> bool {
        self.bank.has_windows()
    }
    pub(super) fn open_bar(&self) {
        if self.has_windows() {
            self.stage.change_windows(|windows| windows.bar = true);
            self.push();
        }
    }
    pub(super) fn open_manager(&self) {
        if self.has_windows() {
            self.stage.change_windows(|windows| {
                windows.manager = true;
                windows.raise_manager += 1;
            });
            self.push();
        }
    }
    pub(super) fn asked_for_window(&self, open: impl FnOnce(&Self)) {
        if self.has_windows() {
            open(self);
        } else {
            self.say(self.text("Окно доступно только в TeraToolbox.exe (с интерфейсом), в CLI его нет."));
        }
    }
    pub(super) fn toggle_bar(&self) {
        if self.stage.windows().bar {
            self.close_bar();
        } else {
            self.asked_for_window(Self::open_bar);
        }
    }
    fn close_bar(&self) {
        self.stage.change_windows(|windows| windows.bar = false);
        self.changed();
    }
    pub(super) fn new_bar(&self) {
        self.bar_log(true, || format!("manual restart — {}", self.bar_state()));
        self.asked_for_window(|this| {
            this.stage.change_windows(|windows| {
                windows.bar = true;
                windows.new_bar += 1;
            });
            this.push();
        });
    }

    // The log of the button bar.
    pub(super) fn bar_log_file(&self) -> PathBuf {
        self.folder.join("bar-debug.log")
    }
    /// Writes a line if the debugging is on, or `always`.
    fn bar_log(&self, always: bool, text: impl FnOnce() -> String) {
        if !always && !options::on(&self.data(), "gui.barDebug") {
            return;
        }
        let text = text();
        self.chat.log(&format!("[bar-debug] {text}"));
        let file = self.bar_log_file();
        if std::fs::metadata(&file).is_ok_and(|file| file.len() > LOG_SIZE) {
            let _ = std::fs::rename(&file, file.with_extension("log.old"));
        }
        let now = chrono::Local::now().format("%Y-%m-%d %H:%M:%S%.3f");
        // Without access to the file, the Toolbox log still has it.
        if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(file) {
            let _ = writeln!(file, "{now} {text}");
        }
    }
    fn bar_state(&self) -> String {
        let (windows, in_game) = (self.stage.windows(), self.stage.in_game());
        if !windows.bar {
            return format!("bar closed | inGame={in_game} hidden={}", !in_game);
        }
        let data = self.data();
        format!(
            "bar open | onTop={} focusable={} opacity={} transparent={} | hidden={} inGame={in_game} | state pushes={} | restarts={} | instances={}",
            options::on(&data, "gui.barOnTop"), !options::on(&data, "gui.barNoFocus"), options::number(&data, "gui.opacity"),
            options::on(&data, "gui.transparentBg"), !in_game, self.stage.view().number, windows.new_bar, self.all_stages().len()
        )
    }
    pub(super) fn test_bar(self: &Arc<Self>) {
        let state = self.bar_state();
        self.bar_log(true, || format!("BARTEST main: {state}"));
        self.say(format!("bar: {state}"));
        if !self.stage.windows().bar {
            return;
        }
        let since = (self.clock)();
        self.state().test_since = Some(since);
        self.stage.change_windows(|windows| windows.test_bar += 1);
        let this = self.clone();
        self.start(async move {
            this.sleep(3000).await;
            if this.state().test_since.take_if(|now| *now == since).is_some() {
                this.bar_log(true, || "BARTEST: page did not answer in 3 s".into());
                this.say("bar page: NO ANSWER in 3 s (page is frozen)");
            }
        });
    }
    pub(super) fn set_bar_debug(&self, on: bool) {
        let result = self.edit(|data| data["gui"]["barDebug"] = json!(on));
        self.failed(result);
        let state = if on { "ON" } else { "OFF" };
        self.bar_log(true, || format!("=== bar debug {state} (preset-switch {}) ===", MOD_VERSION));
        if on {
            self.bar_log(true, || format!("settings: {}", self.data()["gui"]));
            self.bar_log(true, || format!("now: {}", self.bar_state()));
        }
    }

    // The keys.
    /// Takes the keys of this character's presets, and lets go of the ones before.
    pub(super) fn set_hotkeys(&self) {
        let on = options::on(&self.data(), "hotkeysEnabled") && self.me().is_some() && self.stage.in_game();
        let mut keys = Vec::new();
        for entry in self.entries() {
            if let Some(key) = entry.preset["hotkey"].as_str().filter(|key| on && !key.is_empty()) {
                keys.push((key.to_owned(), entry.name));
            }
        }
        let taken = self.with_hotkeys(!keys.is_empty(), |hotkeys| {
            hotkeys.set(&keys.iter().map(|(key, _)| key.clone()).collect::<Vec<_>>())
        });
        {
            let mut state = self.state();
            state.keys = keys;
            state.taken_keys = taken.unwrap_or_default();
        }
        self.changed();
    }
    /// The keys are only for the app, like the windows.
    fn with_hotkeys<R>(&self, start: bool, act: impl FnOnce(&Hotkeys) -> R) -> Option<R> {
        let mut hotkeys = self.stage.hotkeys.lock().unwrap();
        if hotkeys.is_none() && start && self.has_windows() {
            let stage = Arc::downgrade(&self.stage);
            *hotkeys = Hotkeys::start(Arc::new(move |key| {
                if let Some(stage) = stage.upgrade() {
                    stage.send(Action::Press(key.to_owned()));
                }
            }));
        }
        hotkeys.as_ref().map(act)
    }

    // What the player does.
    pub(super) fn failed<T>(&self, result: Result<T>) -> Option<T> {
        let error = match result {
            Ok(value) => return Some(value),
            Err(error) => format!("{error:#}"),
        };
        self.runtime.record_error(format!("Preset Switch: {error}"));
        self.report(self.fill("Ошибка: {err}", &[("err", &error)]), Level::Error);
        None
    }
    /// Changes the presets. The keys follow. Reports what went wrong.
    fn arrange<R>(&self, change: impl FnOnce(&mut Value) -> Result<R, String>) -> Option<R> {
        match self.failed(self.edit(change))? {
            Ok(value) => {
                self.set_hotkeys();
                Some(value)
            }
            Err(error) => {
                self.report(error, Level::Error);
                None
            }
        }
    }
    pub(super) fn act(self: &Arc<Self>, action: Action) {
        if !matches!(action, Action::BarLog(_) | Action::BarSays(_)) {
            self.bar_log(false, || format!("<- {}", format!("{action:?}").chars().take(200).collect::<String>()));
        }
        let me = self.me();
        let me = me.as_deref();
        let language = self.language();
        match action {
            Action::Apply(name, source) => self.switch(&name, source),
            Action::Press(key) => {
                let name = self.state().keys.iter().find(|(own, _)| *own == key).map(|(_, name)| name.clone());
                if let Some(name) = name {
                    self.switch(&name, Source::Hotkey);
                }
            }
            Action::Save(name) => {
                let name = name.trim();
                if !transfer::valid_name(name) {
                    return self.report(self.text("Имя пресета: буквы, цифры, «-» и «_», до 24 символов."), Level::Error);
                }
                match self.save(name) {
                    None => self.report(self.text("Персонаж не определён — зайдите в игру."), Level::Error),
                    Some(missing) if missing.is_empty() => {
                        self.report(self.fill("Пресет «{name}» сохранён.", &[("name", &name)]), Level::Good);
                    }
                    Some(missing) => self.report(
                        self.fill("«{name}» сохранён без: {list}. Откройте эти окна в игре и сохраните ещё раз.", &[("name", &name), ("list", &missing.join(", "))]),
                        Level::Warning,
                    ),
                }
                self.set_hotkeys();
            }
            Action::Delete(name) => {
                if self.arrange(|data| Ok(store::delete(data, me, &name))) == Some(true) {
                    self.report(self.fill("Пресет «{name}» удалён.", &[("name", &name)]), Level::Good);
                }
            }
            Action::Rename(from, to) => drop(self.arrange(|data| store::rename(data, me, &from, &to, language))),
            Action::Move(name, down) => drop(self.arrange(|data| Ok(store::shift(data, me, &name, down)))),
            Action::Copy(name) => {
                if let Some(name) = self.copy(&name, None).and_then(|copied| self.arrange(|_| copied)) {
                    self.report(self.fill("Создана копия «{name}». Поменяйте в ней что нужно.", &[("name", &name)]), Level::Good);
                    self.push();
                    self.stage.change_windows(|windows| windows.edit = (windows.edit.0 + 1, name));
                }
            }
            Action::SetScope(name, scope) => {
                let Some(me) = me else { return };
                self.arrange(|data| store::set_scope(data, me, &name, scope, language));
            }
            Action::Update(name, patch) => self.update(&name, &patch),
            Action::Set(key, on) if key == "gui.barDebug" => {
                let on = toolbox_plugin::settings::truthy(&on);
                if on != options::on(&self.data(), "gui.barDebug") {
                    self.set_bar_debug(on);
                }
            }
            Action::Set(key, value) => self.set(&key, &value),
            Action::Forget => {
                self.forget();
                self.report(self.text("Выученные пакеты забыты. Переключите всё в игре вручную один раз."), Level::Warning);
            }
            Action::AddIcon { name, svg, tint, preset } => self.add_icon(&name, &svg, tint, preset.as_deref()),
            Action::TintIcon(id, tint) => {
                self.failed(self.edit(|data| {
                    if let Some(icon) = data["customIcons"].get_mut(&id) {
                        icon["tint"] = json!(tint);
                    }
                }));
            }
            Action::DeleteIcon(id) => {
                if let Some(Some(name)) = self.failed(self.edit(|data| store::delete_icon(data, &id))) {
                    self.report(self.fill("Иконка «{name}» удалена.", &[("name", &name)]), Level::Good);
                }
            }
            Action::Export(name, file) => match self.export(name.as_deref()) {
                Some(data) => match self.write(&file, &data) {
                    Ok(text) => self.report(text, Level::Good),
                    Err(text) => self.report(text, Level::Error),
                },
                None => self.report(self.text("Этот пресет ещё не сохранён для персонажа — выгружать нечего."), Level::Error),
            },
            Action::Import(file) => match self.import(&file) {
                Ok(text) => self.report(text, Level::Good),
                Err(text) => self.report(text, Level::Error),
            },
            Action::OpenManager => self.open_manager(),
            Action::CloseManager => {
                self.stage.change_windows(|windows| windows.manager = false);
                self.changed();
            }
            Action::ToggleBar => self.toggle_bar(),
            Action::CloseBar => self.close_bar(),
            Action::NewBar => self.new_bar(),
            Action::TestBar => self.test_bar(),
            Action::Center => {
                self.failed(self.edit(|data| {
                    for (key, value) in [("position", json!(null)), ("size", json!(null)), ("barPosition", json!(null)),
                        ("opacity", json!(100)), ("idleOpacity", json!(100)), ("zoom", json!(100))] {
                        data["gui"][key] = value;
                    }
                }));
                self.stage.change_windows(|windows| windows.center += 1);
            }
            Action::BarSays(text) => {
                let since = self.state().test_since.take();
                let took = since.map_or(-1, |since| (self.clock)().saturating_sub(since) as i64);
                let text = format!("page answered in {took} ms: {}", text.chars().take(1500).collect::<String>());
                self.bar_log(true, || format!("BARTEST page: {text}"));
                self.say(format!("bar page: {text}"));
            }
            Action::BarLog(text) => self.bar_log(false, || format!("bar page: {}", text.chars().take(500).collect::<String>())),
        }
    }
    /// The new name, or why not. Nothing if the settings can't be saved.
    pub(super) fn copy(&self, name: &str, to: Option<&str>) -> Option<Result<String, String>> {
        let (me, language) = (self.me(), self.language());
        let now = chrono::Utc::now().timestamp_millis() as u64;
        self.failed(self.edit(|data| store::copy(data, me.as_deref(), name, to, now, language)))
    }
    pub(super) fn forget(&self) {
        self.failed(self.edit(|data| data["learned"] = options::defaults()["learned"].take()));
    }
    fn set(&self, key: &str, value: &Value) {
        let Some(value) = options::check(key, value) else { return };
        self.failed(self.edit(|data| match key.split_once('.') {
            Some((group, key)) => data[group][key] = value,
            None => data[key] = value,
        }));
        if key == "hotkeysEnabled" {
            self.set_hotkeys();
        }
        self.push();
    }
    pub(super) fn update(&self, name: &str, patch: &Value) {
        let mut clean = json!({});
        let mut keep = |key: &str, fine: &dyn Fn(&str) -> bool| {
            if patch[key].as_str().is_some_and(fine) {
                clean[key] = patch[key].clone();
            }
        };
        keep("icon", &transfer::is_icon);
        keep("color", &transfer::is_color);
        keep("hotkey", &|_| true);
        if !patch["showOnBar"].is_null() {
            clean["showOnBar"] = json!(toolbox_plugin::settings::truthy(&patch["showOnBar"]));
        }
        for part in PARTS {
            if !patch["parts"][part].is_null() {
                clean["parts"][part] = json!(toolbox_plugin::settings::truthy(&patch["parts"][part]));
            }
        }
        if let Some(key) = clean["hotkey"].as_str().filter(|key| !key.is_empty()) {
            let other = self.entries().into_iter().find(|entry| entry.name != name && entry.preset["hotkey"] == key);
            if let Some(other) = other {
                return self.report(self.fill("Клавиша {key} уже назначена пресету «{name}».", &[("key", &key), ("name", &other.name)]), Level::Error);
            }
            if self.with_hotkeys(true, |hotkeys| hotkeys.is_free(key)) == Some(false) {
                return self.report(self.fill("Клавишу {key} занял другой процесс или она не поддерживается. Выберите другую.", &[("key", &key)]), Level::Error);
            }
        }
        let me = self.me();
        self.failed(self.edit(|data| store::update(data, me.as_deref(), name, &clean)));
        if clean.get("hotkey").is_some() {
            self.set_hotkeys();
        }
    }
    fn add_icon(&self, name: &str, picture: &str, tint: bool, preset: Option<&str>) {
        if !svg::is_safe(picture) {
            return self.report(self.text("Файл не похож на безопасную SVG-иконку (скрипты, внешние ссылки и встроенные картинки не допускаются, размер до 150 КБ)."), Level::Error);
        }
        if self.data()["customIcons"].as_object().is_some_and(|icons| icons.len() >= svg::MOST_ICONS) {
            return self.report(self.fill("Можно загрузить не больше {n} своих иконок. Удалите ненужные.", &[("n", &svg::MOST_ICONS)]), Level::Error);
        }
        let (id, name) = (svg::id(picture), svg::name(name, &self.text("Иконка")));
        let me = self.me();
        let saved = self.failed(self.edit(|data| {
            data["customIcons"][&id] = json!({"name":name,"svg":picture,"tint":tint});
            if let Some(preset) = preset {
                store::update(data, me.as_deref(), preset, &json!({"icon":id}));
            }
        }));
        if saved.is_some() {
            self.report(self.fill("Иконка «{name}» загружена.", &[("name", &name)]), Level::Good);
        }
    }

    // Files.
    pub(super) fn backups(&self) -> PathBuf {
        self.folder.join("backups")
    }
    /// One preset, or everything without a name.
    pub(super) fn export(&self, name: Option<&str>) -> Option<Value> {
        let (data, me) = (self.data(), self.me());
        match name {
            Some(name) => store::share(&data, me.as_deref(), &self.model.me.snapshot()["class"], name),
            None => Some(store::backup(&data, me.as_deref())),
        }
    }
    /// Writes a file, and returns what to say about it.
    pub(super) fn write(&self, file: &Path, data: &Value) -> Result<String, String> {
        let write = || -> Result<()> {
            if let Some(folder) = file.parent() {
                std::fs::create_dir_all(folder)?;
            }
            let mut bytes = Vec::new();
            let indent = serde_json::ser::PrettyFormatter::with_indent(b" ");
            serde::Serialize::serialize(data, &mut serde_json::Serializer::with_formatter(&mut bytes, indent))?;
            std::fs::write(file, bytes)?;
            Ok(())
        };
        write().map_err(|error| self.fill("Не удалось записать файл: {err}", &[("err", &format!("{error:#}"))]))?;
        let file = file.display();
        Ok(if data["kind"] == "backup" {
            self.fill("Резервная копия сохранена ({n} пресетов): {file}", &[("n", &store::count(data)), ("file", &file)])
        } else {
            let name = data["preset"]["name"].as_str().unwrap_or("");
            self.fill("Пресет «{name}» выгружен: {file}", &[("name", &name), ("file", &file)])
        })
    }
    pub(super) fn import(&self, file: &Path) -> Result<String, String> {
        let unreadable = |error: std::io::Error| self.fill("Не удалось прочитать файл: {err}", &[("err", &error)]);
        if std::fs::metadata(file).map_err(unreadable)?.len() > transfer::MAX_FILE {
            return Err(self.text("Файл слишком большой."));
        }
        let text = String::from_utf8_lossy(&std::fs::read(file).map_err(unreadable)?).into_owned();
        let file = transfer::parse(&text).map_err(|error| self.text(error))?;
        let (me, class, language) = (self.me(), self.model.me.snapshot()["class"].clone(), self.language());
        let text = self
            .edit(|data| store::import(data, me.as_deref(), &class, &file, language))
            .map_err(|error| self.fill("Ошибка: {err}", &[("err", &format!("{error:#}"))]))??;
        self.set_hotkeys();
        Ok(text)
    }
}
