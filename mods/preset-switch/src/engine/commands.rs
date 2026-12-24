//! `preset` in chat.
use super::{
    int, options, store,
    switch::{chosen_options, glyphs},
    text::LANGUAGES,
    transfer, wire, Mod, Source,
};
use anyhow::Result;
use serde_json::{json, Value};
use std::{
    path::Path,
    sync::{atomic::Ordering, Arc},
};
use toolbox_plugin::{Dispatch, HookFilter, HookOptions, RawHookOutcome};

/// Sent all the time, so left out while debugging.
const NOISY: [&str; 18] = [
    "C_PLAYER_LOCATION", "C_NOTIFY_LOCATION_IN_ACTION", "C_NOTIFY_LOCATION_IN_DASH", "C_START_SKILL",
    "C_START_TARGETED_SKILL", "C_START_COMBO_INSTANT_SKILL", "C_START_INSTANCE_SKILL", "C_START_INSTANCE_SKILL_EX",
    "C_PRESS_SKILL", "C_CAN_LOCKON_TARGET", "C_PONG", "C_REQUEST_GAMESTAT_PING", "C_UPDATE_REACTION_POS",
    "C_CANCEL_SKILL", "C_HIT_USER_PROJECTILE", "C_VISIT_NEW_SECTION", "C_PLAYER_FLYING_LOCATION", "C_NOTIMELINE_SKILL",
];
const LOGGED: [&str; 4] = ["CREST", "_EP_", "EPPERK", "POLISHING"];

pub(super) fn register(this: &Arc<Mod>, runtime: &mut toolbox_plugin::runtime::Runtime) -> Result<()> {
    let mod_ = this.clone();
    runtime.register_command(&this.owner, &["preset"], move |_, dispatch, args| {
        mod_.command(dispatch, args)?;
        mod_.step(dispatch)?;
        Ok(Value::Null)
    })
}
fn part(word: &str) -> Option<&'static str> {
    Some(match word {
        "equip" | "экип" => "equip",
        "costume" | "костюмы" => "costume",
        "servant" | "pet" | "помощник" => "servant",
        "cards" | "карты" => "cards",
        "talents" | "таланты" => "talents",
        "crests" | "glyphs" | "символы" => "crests",
        "polish" | "улучшения" => "polish",
        _ => return None,
    })
}

impl Mod {
    fn command(self: &Arc<Self>, dispatch: &mut Dispatch, args: &[String]) -> Result<()> {
        let first = args.first().map_or("", String::as_str);
        let arg = |index: usize| args.get(index).map_or("", String::as_str);
        let name = arg(1);
        let on = |index: usize| arg(index).to_lowercase() != "off";
        match first.to_lowercase().as_str() {
            "" | "help" => {
                self.help();
                self.status();
            }
            "save" => {
                self.save(name);
                self.set_hotkeys();
            }
            "load" | "use" => self.switch(name, Source::Chat),
            "list" => {
                let star = |entry: &store::Entry| if Self::is_shared(entry) { "*" } else { "" };
                let names: Vec<_> = self.entries().iter().map(|entry| format!("{}{}", entry.name, star(entry))).collect();
                let me = self.me().unwrap_or_default();
                self.say(self.fill("Пресеты {char}: {list}", &[("char", &me), ("list", &self.list(&names))]));
            }
            "show" => self.show(name),
            "del" | "delete" => {
                let me = self.me();
                if self.failed(self.edit(|data| store::delete(data, me.as_deref(), name))) == Some(true) {
                    self.set_hotkeys();
                    self.say(self.fill("Пресет «{name}» удалён.", &[("name", &name)]));
                } else {
                    self.say(self.text("Нет такого пресета."));
                }
            }
            "status" => self.status(),
            "gui" | "ui" => self.asked_for_window(Self::open_manager),
            "bar" | "панель" => self.toggle_bar(),
            "lock" | "закрепить" => {
                let locked = !options::on(&self.data(), "gui.barLocked");
                self.edit(|data| data["gui"]["barLocked"] = json!(locked))?;
                self.say(self.text(if locked {
                    "Панель кнопок закреплена: перетаскивание отключено."
                } else {
                    "Панель кнопок откреплена: её можно перетаскивать."
                }));
            }
            "lang" | "language" | "язык" => {
                let code = name.to_lowercase();
                let Some((code, language)) = LANGUAGES.iter().find(|(known, _)| *known == code) else {
                    let known = LANGUAGES.map(|(code, _)| code).join(", ");
                    self.say(self.fill("Пример: preset lang en (языки: {list})", &[("list", &known)]));
                    return Ok(());
                };
                self.edit(|data| data["language"] = json!(code))?;
                self.say(self.fill("Язык интерфейса: {lang}.", &[("lang", language)]));
            }
            "part" => match part(&arg(2).to_lowercase()).filter(|_| self.entry(name).is_some()) {
                Some(part) => {
                    self.update(name, &json!({"parts":{part:on(3)}}));
                    let state = self.text(if on(3) { "вкл" } else { "выкл" });
                    self.say(self.fill("«{name}»: {part} {state}.", &[("name", &name), ("part", &part), ("state", &state)]));
                }
                None => self.say(self.text("Пример: preset part tank equip off (части: equip, costume, servant, cards, talents, crests, polish)")),
            },
            "glyphs" => {
                if self.entry(name).is_none() {
                    self.say(self.text("Нет такого пресета."));
                    return Ok(());
                }
                self.update(name, &json!({"parts":{"crests":on(2)}}));
                let text = if on(2) { "Символы для «{name}» переключаются." } else { "Символы для «{name}» не трогаются." };
                self.say(self.fill(text, &[("name", &name)]));
            }
            "debug" => self.toggle_debug(dispatch)?,
            "copy" => {
                if name.is_empty() {
                    self.say(self.text("Пример: preset copy dd dd-boss"));
                    return Ok(());
                }
                let Some(copied) = self.copy(name, Some(arg(2)).filter(|to| !to.is_empty())) else { return Ok(()) };
                self.say(copied.map_or_else(
                    |error| error,
                    |name| self.fill("Создана копия «{name}». Поменяйте в ней что нужно.", &[("name", &name)]),
                ));
                self.set_hotkeys();
            }
            "backup" => self.write_backup(None),
            "export" => self.write_backup(Some(name)),
            "import" => {
                let file = args[1..].join(" ");
                let file = file.trim();
                let file = file.strip_prefix('"').unwrap_or(file);
                let file = file.strip_suffix('"').unwrap_or(file);
                if file.is_empty() {
                    let folder = self.backups();
                    self.say(self.fill("Пример: preset import presets-backup_2026-11-29_12-00.json (файл из папки {dir} или полный путь)", &[("dir", &folder.display())]));
                    return Ok(());
                }
                self.say(self.import(&self.backups().join(Path::new(file))).unwrap_or_else(|error| error));
            }
            "bardebug" => {
                let on = match name.to_lowercase().as_str() {
                    "on" => true,
                    "off" => false,
                    _ => !options::on(&self.data(), "gui.barDebug"),
                };
                self.set_bar_debug(on);
                let text = if on {
                    "Отладка панели включена. Журнал: {file}. На панели появилась строка состояния: часы в ней идут каждую секунду. Когда панель зависнет, наберите /8 preset bartest и пришлите файл журнала."
                } else {
                    "Отладка панели выключена. Журнал остался: {file}"
                };
                self.say(self.fill(text, &[("file", &self.bar_log_file().display())]));
            }
            "bartest" => self.test_bar(),
            "barreset" => {
                self.new_bar();
                self.say(self.text("Панель кнопок пересоздана."));
            }
            "forget" => {
                self.forget();
                self.say(self.text("Выученные пакеты забыты. Переключите всё вручную один раз, чтобы мод выучил их заново."));
            }
            word @ ("on" | "off") => {
                self.edit(|data| data["enabled"] = json!(word == "on"))?;
                self.say(self.text(if word == "on" { "Мод включён." } else { "Мод выключен." }));
            }
            _ => self.switch(first, Source::Chat),
        }
        Ok(())
    }
    fn list(&self, names: &[String]) -> String {
        if names.is_empty() { self.text("нет") } else { names.join(", ") }
    }
    fn write_backup(&self, name: Option<&str>) {
        let Some(data) = self.export(name) else {
            return self.say(self.text("Пример: preset export tank (пресет должен быть сохранён для этого персонажа)"));
        };
        let file = self.backups().join(transfer::file_name(name));
        self.say(self.write(&file, &data).unwrap_or_else(|error| error));
    }
    fn help(&self) {
        for line in [
            "preset save <имя> — сохранить текущие экипировку, символы, таланты и улучшения",
            "preset <имя> — включить пресет",
            "preset list | show <имя> | copy <имя> [новое] | del <имя> | part <имя> equip|costume|servant|cards|talents|crests|polish on|off | backup | export <имя> | import <файл> | gui | bar | lock | lang ru|en | status | debug | bardebug | bartest | barreset | forget | on | off",
        ] {
            self.say(self.text(line));
        }
    }
    fn status(&self) {
        let known = |number: Option<usize>| number.map_or("?".into(), |number| number.to_string());
        let page = self.state().page.map_or("?".into(), |page| (page + 1).to_string());
        self.say(self.fill(
            "Персонаж: {char} | страница талантов: {page} | символов вкл.: {crests} | улучшений: {polish}",
            &[("char", &self.me().unwrap_or("—".into())), ("page", &page), ("crests", &known(self.crests_on().map(|on| on.len()))),
                ("polish", &known(self.options_on()))],
        ));
        let (entries, worn) = (self.entries(), self.worn());
        let names: Vec<_> = entries.iter().map(|entry| entry.name.clone()).collect();
        let active: Vec<_> = entries.iter()
            .filter(|entry| Self::is_active(entry.unsaved, &self.matches(&entry.preset, &worn)))
            .map(|entry| entry.name.clone())
            .collect();
        let mut text = self.fill("Пресеты: {list}", &[("list", &self.list(&names))]);
        if !active.is_empty() {
            text += &self.fill(" | сейчас надет: {list}", &[("list", &active.join(", "))]);
        }
        self.say(text);
        let learned = self.learned();
        let count = |number: usize, template: bool| format!("{number}{}", if template { self.text(" (+шаблон)") } else { String::new() });
        let list = self.text(if self.data()["learned"]["polishListRequest"].is_null() { "нет" } else { "да" });
        self.say(self.fill(
            "Выучено пакетов: страниц талантов {ep}, опций улучшения {polish}, запрос списка: {list}",
            &[("ep", &count(learned.pages, learned.page_template)), ("polish", &count(learned.polish, learned.polish_template)), ("list", &list)],
        ));
    }
    fn show(self: &Arc<Self>, name: &str) {
        let Some(entry) = self.entry(name) else {
            return self.say(self.fill("Пресет «{name}» не найден.", &[("name", &name)]));
        };
        let (this, name) = (self.clone(), name.to_owned());
        self.start(async move {
            let preset = &entry.preset;
            let [_, _, _, _, talents, crests, polish] = this.matches(preset, &this.worn());
            let mark = |same: Option<bool>| match same {
                None => "?".into(),
                Some(true) => this.text("совпадает"),
                Some(false) => this.text("отличается"),
            };
            let page = int(&preset["epPreset"]).map_or("—".into(), |page| (page + 1).to_string());
            this.say(this.fill("«{name}»: страница талантов {page} [{mark}]", &[("name", &name), ("page", &page), ("mark", &mark(talents))]));
            if let Some(ids) = glyphs(&preset["crests"]) {
                let count = ids.len();
                let names = this.names("StrSheet_Crest", ids).await.join(", ");
                this.say(this.fill("Символы ({n}) [{mark}]: {list}", &[("n", &count), ("mark", &mark(crests)), ("list", &names)]));
            }
            if preset["polish"].is_object() {
                let options = chosen_options(&preset["polish"]);
                let names = this.names("StrSheet_SkillPolishingEffect", options.iter().map(|(_, id)| *id).collect()).await;
                let lines: Vec<_> = options.iter().zip(names).map(|((group, _), name)| format!("{group}: {name}")).collect();
                let list = if lines.is_empty() { "—".into() } else { lines.join("; ") };
                this.say(this.fill("Улучшение умений [{mark}]: {list}", &[("mark", &mark(polish)), ("list", &list)]));
            }
            this.say_unknown(&name, preset);
        });
    }
    fn toggle_debug(self: &Arc<Self>, dispatch: &mut Dispatch) -> Result<()> {
        let on = !self.debug.fetch_xor(true, Ordering::AcqRel);
        let mut sniffer = self.sniffer.lock().unwrap();
        if let Some(hook) = sniffer.take() {
            dispatch.unhook(hook);
        }
        if on {
            let options = HookOptions {
                order: -1000.,
                filter: HookFilter { fake: None, incoming: None, modified: None, silenced: None },
                once: false,
            };
            let this = Arc::downgrade(self);
            *sniffer = Some(self.runtime.clone().hook_raw(&self.owner, dispatch, "*", options, move |dispatch, code, data, incoming, fake, _| {
                if let Some(this) = this.upgrade() {
                    this.sniff(dispatch, code, data, incoming, fake);
                }
                RawHookOutcome::Pass
            })?);
        }
        self.say(self.text(if on {
            "Отладка включена: клиентские пакеты пишутся в чат и в лог toolbox."
        } else {
            "Отладка выключена."
        }));
        Ok(())
    }
    fn sniff(&self, dispatch: &Dispatch, code: u16, data: &[u8], incoming: bool, fake: bool) {
        let name = dispatch.name_for_opcode(code).map_or_else(|| format!("#{code}"), str::to_owned);
        let wanted = if incoming { LOGGED.iter().any(|word| name.contains(word)) } else { !NOISY.contains(&name.as_str()) };
        if !wanted {
            return;
        }
        let body = wire::hex(data.get(wire::start(dispatch, &name)..).unwrap_or(&[]));
        let (arrow, mark) = (if incoming { "<-" } else { "->" }, if fake { " [fake]" } else { "" });
        self.chat.log(&format!("{arrow}{mark} {name} ({}b) {body}", data.len()));
        if !incoming && !fake {
            let short = if body.len() > 48 { format!("{}…", &body[..48]) } else { body };
            self.say(format!("-> {name} {short}"));
        }
    }
}
