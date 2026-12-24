//! Saving a preset, and switching to one: talents, glyphs, skill options, gear, cards, servant.
use super::{
    int, filled, options,
    store::{self, Entry, Scope},
    tasks::Reply,
    transfer::PARTS,
    wire, Level, Mod, Out, Servant, Source, Worn, COSTUMES, GEAR,
};
use serde_json::{json, Map, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::Display,
    sync::Arc,
};

/// What a switch says about one part, and whether something is wrong with it.
type Said = (String, bool);

/// The saved items by slot.
pub(super) fn slots(saved: &Value) -> BTreeMap<u32, Value> {
    saved.as_object().into_iter().flatten().filter_map(|(slot, item)| Some((slot.parse().ok()?, item.clone()))).collect()
}
/// The saved skill options, by group.
pub(super) fn chosen_options(saved: &Value) -> Vec<(i64, i64)> {
    let mut all: Vec<_> = saved.as_object().into_iter().flatten()
        .filter_map(|(group, option)| Some((group.parse().ok()?, int(option)?)))
        .collect();
    all.sort_unstable();
    all
}
pub(super) fn glyphs(saved: &Value) -> Option<Vec<i64>> {
    Some(saved.as_array()?.iter().filter_map(int).collect())
}
fn same(one: &[i64], other: &[i64]) -> bool {
    one.len() == other.len() && BTreeSet::from_iter(one) == BTreeSet::from_iter(other)
}
pub(super) fn servants(saved: &Value) -> &[Value] {
    saved.as_array().map_or(&[], Vec::as_slice)
}

impl Mod {
    pub(super) fn entry(&self, name: &str) -> Option<Entry> {
        store::entry(&self.data(), self.me().as_deref(), name)
    }
    pub(super) fn entries(&self) -> Vec<Entry> {
        store::entries(&self.data(), self.me().as_deref())
    }
    pub(super) fn slot_name(&self, slot: u32) -> String {
        let name = match slot {
            1 => "оружие",
            3 => "нагрудник",
            4 => "перчатки",
            5 => "обувь",
            6 | 7 => "серьга",
            8 | 9 => "кольцо",
            10 => "ожерелье",
            11 => "бельё",
            12 => "голова",
            13 => "маска",
            14 => "костюм: голова",
            15 => "костюм: лицо",
            16 => "облик оружия",
            17 => "костюм",
            18 => "спина",
            19 => "пояс",
            20 => "брошь",
            21 => "следы",
            22 | 23 => "реликвия",
            _ => return self.fill("слот {n}", &[("n", &slot)]),
        };
        self.text(name)
    }
    /// Whether each part is the way the preset wants it. Nothing if that can't be said, or if the part
    /// is off.
    pub(super) fn matches(&self, preset: &Value, worn: &BTreeMap<u32, Worn>) -> [Option<bool>; 7] {
        let crests = self.crests_on();
        let gear = |saved: &Value| (!worn.is_empty()).then(|| Self::differing(worn, &slots(saved)).is_empty());
        PARTS.map(|part| {
            if !store::part_on(preset, part) {
                return None;
            }
            match part {
                "equip" if preset["equip"].is_object() => gear(&preset["equip"]),
                "costume" if filled(&preset["costume"]) => gear(&preset["costume"]),
                "servant" if filled(&preset["servants"]) => {
                    Some(servants(&preset["servants"]).iter().all(|servant| self.is_out(&servant["dbid"])))
                }
                "cards" => Some(int(&preset["cardPreset"])? == self.state().card_preset?),
                "talents" => Some(int(&preset["epPreset"])? == self.state().page?),
                "crests" => Some(same(&glyphs(&preset["crests"])?, crests.as_ref()?)),
                "polish" if preset["polish"].is_object() => {
                    let state = self.state();
                    let now = state.polish.as_ref()?;
                    Some(chosen_options(&preset["polish"]).iter().all(|(group, option)| now.get(group) == Some(option)))
                }
                _ => None,
            }
        })
    }

    /// Everything the character has right now, and the names of what the game hasn't told yet.
    fn snapshot(&self) -> (Map<String, Value>, Vec<String>) {
        let mut contents = Map::new();
        let mut missing = Vec::new();
        let mut keep = |key: &str, name: &str, value: Option<Value>| match value {
            Some(value) => drop(contents.insert(key.into(), value)),
            None => missing.push(self.text(name)),
        };
        let now = chrono::Utc::now().timestamp_millis();
        let worn = self.worn();
        let gear = |slots: &[u32]| {
            let items = slots.iter().filter_map(|slot| Some((slot, worn.get(slot)?)));
            let saved: Map<_, _> = items
                .map(|(slot, worn)| (slot.to_string(), json!({"id":worn.id,"dbid":worn.item.dbid.to_string(),
                    "passivitySet":worn.item.set,"crystals":worn.item.crystals,"name":worn.name})))
                .collect();
            (!worn.is_empty()).then_some(Value::from(saved))
        };
        keep("savedAt", "", Some(json!(now)));
        keep("crests", "символы", self.crests_on().map(|crests| json!(crests)));
        let state = self.state();
        keep("epPreset", "таланты", state.page.map(|page| json!(page)));
        let polish = state.polish.as_ref().map(|polish| {
            let on = polish.iter().filter(|(_, option)| **option != 0);
            Value::from(on.map(|(group, option)| (group.to_string(), json!(option))).collect::<Map<_, _>>())
        });
        keep("polish", "улучшение умений", polish);
        keep("equip", "экипировка", gear(&GEAR));
        if let Some(costume) = gear(&COSTUMES) {
            keep("costume", "", Some(costume));
        }
        let servants = state.servants.values()
            .map(|Servant { id, dbid, kind, name }| json!({"id":id,"dbid":dbid,"type":kind,"name":name}));
        keep("servants", "", Some(servants.collect()));
        keep("cardPreset", "карты", state.card_preset.map(|preset| json!(preset)));
        (contents, missing)
    }
    /// Saves the preset and tells about it in chat. Returns what the game hasn't told yet, or nothing if
    /// it wasn't saved.
    pub(super) fn save(&self, name: &str) -> Option<Vec<String>> {
        if name.is_empty() {
            self.say(self.text("Укажите имя: preset save tank"));
            return None;
        }
        let Some(me) = self.me() else {
            self.say(self.text("Персонаж не определён — зайдите в игру."));
            return None;
        };
        let (contents, missing) = self.snapshot();
        let saved = Value::from(contents.clone());
        if let Err(error) = self.edit(|data| store::save(data, &me, name, contents)) {
            self.say(self.fill("Ошибка: {err}", &[("err", &format!("{error:#}"))]));
            return None;
        }
        let count = |key: &str| match &saved[key] {
            Value::Object(items) => items.len().to_string(),
            Value::Array(items) => items.len().to_string(),
            _ => "—".into(),
        };
        let page = int(&saved["epPreset"]).map_or("—".into(), |page| (page + 1).to_string());
        self.say(self.fill(
            "Пресет «{name}» сохранён: экипировка {equip}, символов {crests}, страница талантов {page}, опций улучшения {polish}.",
            &[("name", &name), ("equip", &count("equip")), ("crests", &count("crests")), ("page", &page), ("polish", &count("polish"))],
        ));
        if !missing.is_empty() {
            self.say(self.fill(
                "Не сохранено (сервер ещё не прислал данные): {list}. Откройте соответствующие окна или перезайдите на персонажа и сохраните снова.",
                &[("list", &missing.join(", "))],
            ));
        }
        self.say_unknown(name, &saved);
        Some(missing)
    }
    /// Which packets the mod still has to learn for this preset.
    pub(super) fn say_unknown(&self, name: &str, preset: &Value) {
        let mut hints = Vec::new();
        if let Some(page) = int(&preset["epPreset"]).filter(|page| self.page_packet(*page).is_none()) {
            hints.push(self.fill("страница талантов {page}: один раз переключитесь на неё в окне талантов", &[("page", &(page + 1))]));
        }
        for (group, id) in chosen_options(&preset["polish"]) {
            if self.polish_packet(group, id).is_none() {
                hints.push(self.fill("улучшение {id}: один раз выберите эту опцию в окне «Улучшение умений»", &[("id", &id)]));
            }
        }
        if !hints.is_empty() {
            self.say(self.fill("Для «{name}» мод ещё не знает пакеты: {list}.", &[("name", &name), ("list", &hints.join("; "))]));
        }
    }

    fn delay(&self) -> u64 {
        int(options::read(&self.data(), "delay")).unwrap_or(0).max(200) as u64
    }
    fn busy(&self, busy: bool) {
        self.state().busy = busy.then(|| (self.clock)());
        self.changed();
    }
    /// Turns a preset on.
    pub(super) fn switch(self: &Arc<Self>, name: &str, source: Source) {
        // Without the manager on the screen, nobody would see why a button or a key did nothing.
        let from_game = matches!(source, Source::Bar | Source::Hotkey);
        let chat = source == Source::Chat || self.settings.enabled("chatReports") || from_game && !self.screen.is_manager_seen();
        let entry = self.entry(name);
        let name = entry.as_ref().map_or(name, |entry| &entry.name).to_owned();
        if let Err(refused) = self.may_switch(&name, entry.as_ref()) {
            if chat {
                self.say(refused.clone());
            }
            return self.report(refused, Level::Error);
        }
        let Some(entry) = entry else { return };
        self.busy(true);
        let this = self.clone();
        self.start(async move {
            let mut said = Vec::new();
            this.apply(&entry.preset, &mut said).await;
            let warn = said.iter().any(|(_, warn)| *warn);
            let report = said.into_iter().map(|(text, _)| text).collect::<Vec<_>>().join(" | ");
            let done = this.me().map_or(Ok(()), |me| {
                this.edit(|data| {
                    let character = &mut data["characters"][&me];
                    if !character.is_object() {
                        *character = json!({"builds":{}});
                    }
                    character["active"] = json!(name);
                })
            });
            let (text, shown, level) = match done {
                Ok(()) => {
                    let values: [(&str, &dyn Display); 2] = [("name", &name), ("report", &report)];
                    let level = if warn { Level::Warning } else { Level::Good };
                    (this.fill("Пресет «{name}»: {report}", &values), this.fill("«{name}»: {report}", &values), level)
                }
                Err(error) => {
                    let error = format!("{error:#}");
                    this.runtime.record_error(format!("Preset Switch: {error}"));
                    let values: [(&str, &dyn Display); 1] = [("err", &error)];
                    (this.fill("Ошибка при переключении: {err}", &values), this.fill("Ошибка: {err}", &values), Level::Error)
                }
            };
            if chat {
                this.say(text);
            }
            this.busy(false);
            this.report(shown, level);
        });
    }
    fn may_switch(&self, name: &str, entry: Option<&Entry>) -> Result<(), String> {
        let data = self.data();
        if !options::on(&data, "enabled") {
            return Err(self.text("Мод выключен (preset on)."));
        }
        let busy = self.state().busy;
        if let Some(since) = busy {
            let ms = (self.clock)().saturating_sub(since);
            if ms <= 30_000 {
                return Err(self.text("Подождите, переключение уже идёт."));
            }
            self.warn(&format!("busy flag was stuck for {ms} ms, reset"));
            self.state().busy = None;
        }
        let Some(entry) = entry else {
            return Err(self.fill("Пресет «{name}» не найден. Сохраните: preset save {name}", &[("name", &name)]));
        };
        if entry.unsaved {
            return Err(self.fill("Общий пресет «{name}» ещё не сохранён для этого персонажа: настройте всё в игре и нажмите «Перезаписать текущим» (или /8 preset save {name}).", &[("name", &name)]));
        }
        if options::on(&data, "blockInCombat") && self.model.me.in_combat() {
            return Err(self.text("В бою переключать нельзя."));
        }
        if self.model.me.snapshot()["alive"] == false {
            return Err(self.text("Персонаж мёртв."));
        }
        if self.model.contract.active() && options::word(&data, "crestsWhenBusy") == "abort" && store::part_on(&entry.preset, "crests") {
            if let (Some(wanted), Some(now)) = (glyphs(&entry.preset["crests"]), self.crests_on()) {
                if !same(&wanted, &now) {
                    return Err(self.text("Открыто окно взаимодействия — символы сейчас не сменить. Закройте его и повторите."));
                }
            }
        }
        Ok(())
    }
    async fn apply(self: &Arc<Self>, preset: &Value, said: &mut Vec<Said>) {
        let delay = self.delay();
        let on = |part: &str| store::part_on(preset, part);
        if !PARTS.iter().any(|part| on(part)) {
            said.push((self.text("в пресете не выбрано, что переключать"), false));
        }
        if let (true, Some(page)) = (on("talents"), int(&preset["epPreset"])) {
            said.push((self.apply_talents(page, delay).await, false));
        }
        if let (true, Some(wanted)) = (on("crests"), glyphs(&preset["crests"])) {
            said.push(self.apply_glyphs(wanted, delay).await);
        }
        if on("polish") && filled(&preset["polish"]) {
            said.push((self.apply_polish(chosen_options(&preset["polish"]), delay).await, false));
        }
        // Gear and costumes go in one packet, late because it is the heaviest step.
        let gear: Vec<_> = [("equip", "экипировка"), ("costume", "костюмы")]
            .into_iter()
            .filter(|(part, _)| on(part) && filled(&preset[*part]))
            .map(|(part, label)| (self.text(label), slots(&preset[part])))
            .collect();
        if !gear.is_empty() {
            said.extend(self.apply_gear(gear, delay).await);
        }
        if let (true, Some(cards)) = (on("cards"), int(&preset["cardPreset"])) {
            said.push(self.apply_cards(cards).await);
            self.sleep(delay).await;
        }
        if on("servant") && filled(&preset["servants"]) {
            said.push(self.apply_servants(servants(&preset["servants"]), delay).await);
        }
    }
    async fn apply_talents(self: &Arc<Self>, page: i64, delay: u64) -> String {
        if self.state().page == Some(page) {
            return self.text("таланты: уже");
        }
        let text = match self.page_packet(page) {
            None => self.fill("таланты: пакет неизвестен (переключите страницу {page} вручную один раз)", &[("page", &(page + 1))]),
            Some(packet) => {
                let reply = self.wait(Some(Reply::Page), 3000);
                self.send(Out::Packet(packet));
                let ok = reply.await && self.state().page == Some(page);
                self.text(if ok { "таланты: ок" } else { "таланты: сервер не подтвердил" })
            }
        };
        self.sleep(delay).await;
        text
    }
    async fn apply_glyphs(self: &Arc<Self>, wanted: Vec<i64>, delay: u64) -> Said {
        let Some(now) = self.crests_on() else {
            return (self.text("символы: состояние неизвестно (откройте окно умений)"), false);
        };
        if same(&now, &wanted) {
            return (self.text("символы: уже"), false);
        }
        let in_window = self.model.contract.active();
        if in_window && options::word(&self.data(), "crestsWhenBusy") == "skip" {
            return (self.text("символы: пропущены (открыто окно взаимодействия)"), true);
        }
        let total = wanted.len();
        let target: Vec<_> = {
            let state = self.state();
            wanted.into_iter().filter(|id| state.crests.as_ref().is_some_and(|all| all.contains_key(id))).collect()
        };
        let unknown = total - target.len();
        // Made for someone else. It would only turn this character's own glyphs off.
        if unknown > 0 && target.len() * 2 < total {
            return (self.fill(
                "символы: пропущены — пресет не подходит этому персонажу ({n} из {total} символов ему неизвестны). Настройте символы и нажмите «Перезаписать текущим»",
                &[("n", &unknown), ("total", &total)],
            ), true);
        }
        let mut refused = false;
        // With a window open the server refuses the whole list, so then they go one by one at once.
        if !in_window {
            self.state().crests_refused = false;
            let reply = self.wait(Some(Reply::Glyphs), 2000);
            self.send(Out::Event("C_CREST_APPLY_LIST", 2, json!({"useResetItem":false,"glyphs":target})));
            reply.await;
            refused = self.state().crests_refused;
            self.sleep(delay).await;
        }
        let now = self.crests_on().unwrap_or_default();
        if !same(&now, &target) {
            // First the ones to turn off, so that there are enough points for the others.
            let off = now.iter().filter(|id| !target.contains(id)).map(|id| (*id, false));
            let on = target.iter().filter(|id| !now.contains(id)).map(|id| (*id, true));
            for (id, enable) in off.chain(on) {
                self.send(Out::Event("C_CREST_APPLY", 2, json!({"id":id,"enable":enable})));
                self.sleep(delay).await;
            }
            self.sleep(delay).await;
        }
        let ok = same(&self.crests_on().unwrap_or_default(), &target);
        let mut text = self.text(if ok { "символы: ок" } else { "символы: не применились — закройте окна взаимодействия и повторите" });
        let one_by_one = ok && (in_window || refused);
        if one_by_one {
            text += &self.text(" (открыто окно — переставлены по одному)");
        }
        if unknown > 0 {
            text += &self.fill(" ({n} не изучено)", &[("n", &unknown)]);
        }
        (text, !ok || one_by_one)
    }
    /// Asks for the list of skill options, if the mod knows how.
    async fn ask_options(self: &Arc<Self>) {
        if let Some(packet) = self.polish_list_packet() {
            let reply = self.wait(Some(Reply::PolishList), 2000);
            self.send(Out::Packet(packet));
            reply.await;
        }
    }
    async fn apply_polish(self: &Arc<Self>, wanted: Vec<(i64, i64)>, delay: u64) -> String {
        if self.state().polish.is_none() {
            self.ask_options().await;
        }
        let (mut changed, mut already, mut failed) = (0, 0, Vec::new());
        for (group, option) in wanted {
            let (on, has) = {
                let state = self.state();
                let on = state.polish.as_ref().is_some_and(|polish| polish.get(&group) == Some(&option));
                let known = state.polish.is_some() && !state.polish_groups.is_empty();
                (on, !known || state.polish_groups.get(&option) == Some(&group))
            };
            let without = |why: &str| self.fill(why, &[("id", &option)]);
            if on {
                already += 1;
                continue;
            }
            // Another class's.
            if !has {
                failed.push(without("{id} (нет у персонажа)"));
                continue;
            }
            let Some(packet) = self.polish_packet(group, option) else {
                failed.push(without("{id} (пакет неизвестен)"));
                continue;
            };
            let reply = self.wait(Some(Reply::Polish), 2500);
            self.send(Out::Packet(packet));
            if reply.await {
                if let Some(polish) = &mut self.state().polish {
                    polish.insert(group, option);
                }
                changed += 1;
            } else {
                failed.push(without("{id} (нет ответа)"));
            }
            self.sleep(delay).await;
        }
        let mut parts = Vec::new();
        if changed > 0 {
            parts.push(self.fill("изменено {n}", &[("n", &changed)]));
        }
        if already > 0 {
            parts.push(self.fill("уже {n}", &[("n", &already)]));
        }
        if !failed.is_empty() {
            parts.push(self.fill("ошибка: {list}", &[("list", &failed.join(", "))]));
        }
        let list = if parts.is_empty() { "—".into() } else { parts.join(", ") };
        let text = self.fill("улучшение: {list}", &[("list", &list)]);
        if changed > 0 {
            self.ask_options().await;
        }
        text
    }
    /// `groups` are the gear and the costumes, with what to call them.
    async fn apply_gear(self: &Arc<Self>, groups: Vec<(String, BTreeMap<u32, Value>)>, delay: u64) -> Vec<Said> {
        let already = |part: &String| (self.fill("{part}: уже", &[("part", part)]), false);
        let worn = self.worn();
        if worn.is_empty() {
            let unknown = |(part, _): &(String, _)| (self.fill("{part}: состояние неизвестно (откройте инвентарь)", &[("part", part)]), true);
            return groups.iter().map(unknown).collect();
        }
        let saved: BTreeMap<u32, Value> = groups.iter().flat_map(|(_, items)| items.clone()).collect();
        let different = Self::differing(&worn, &saved);
        if different.is_empty() {
            return groups.iter().map(|(part, _)| already(part)).collect();
        }
        let dbid = |item: &Value| item["dbid"].as_str().and_then(|dbid| dbid.parse::<u64>().ok());
        let owned = |slot: &u32| dbid(&saved[slot]).is_some_and(|dbid| self.model.inventory.item_by_dbid(dbid).is_some());
        let missing: Vec<u32> = different.iter().filter(|slot| !owned(slot)).copied().collect();
        // Everything worn now stays on, except where the preset has something else.
        let mut want: BTreeMap<u32, wire::Item> = worn.into_iter().map(|(slot, worn)| (slot, worn.item)).collect();
        for (slot, item) in saved.iter().filter(|(slot, _)| !missing.contains(slot)) {
            let Some(dbid) = dbid(item) else { continue };
            // A ring or an earring may be on in the other slot.
            want.retain(|other, item| item.dbid != dbid || other == slot || saved.contains_key(other));
            want.insert(*slot, wire::Item {
                slot: *slot,
                dbid,
                set: int(&item["passivitySet"]).unwrap_or(0) as u32,
                crystals: glyphs(&item["crystals"]).unwrap_or_default().into_iter().map(|id| id as u32).collect(),
            });
        }
        let me = self.model.me.snapshot()["gameId"].as_u64().unwrap_or(0);
        let Some(packet) = self.wire.equip(me, &want.into_values().collect::<Vec<_>>()) else {
            return vec![(self.text("экипировка: пакет C_CHANGE_EQUIP_PRESET неизвестен в этой версии"), true)];
        };
        let wearable: BTreeMap<_, _> = saved.iter().filter(|(slot, _)| !missing.contains(slot)).map(|(slot, item)| (*slot, item.clone())).collect();
        let reply = self.wait(Some(Reply::Worn(wearable.clone())), 3000);
        self.send(Out::Packet(packet));
        let ok = reply.await;
        self.sleep(delay).await;

        let left = Self::differing(&self.worn(), &wearable);
        let names = |slots: Vec<u32>| {
            let name = |slot: &u32| saved[slot]["name"].as_str().map_or_else(|| self.slot_name(*slot), str::to_owned);
            slots.iter().map(name).collect::<Vec<_>>().join(", ")
        };
        groups.iter().map(|(part, items)| {
            let own = |slots: &[u32]| slots.iter().filter(|slot| items.contains_key(slot)).copied().collect::<Vec<_>>();
            let (different, left, missing) = (own(&different), own(&left), own(&missing));
            let warn = !left.is_empty() || !missing.is_empty();
            let mut text = if different.is_empty() {
                already(part).0
            } else if left.is_empty() {
                self.fill("{part}: ок ({n})", &[("part", part), ("n", &(different.len() - missing.len()))])
            } else {
                let hint = if ok { String::new() } else { self.text(" — включите /8 preset debug, переоденьтесь вручную и пришлите лог") };
                self.fill("{part}: сервер не надел {items}", &[("part", part), ("items", &names(left))]) + &hint
            };
            if !missing.is_empty() {
                text += &self.fill("; нет в сумке: {items}", &[("items", &names(missing))]);
            }
            (text, warn)
        }).collect()
    }
    async fn apply_cards(self: &Arc<Self>, preset: i64) -> Said {
        if self.state().card_preset == Some(preset) {
            return (self.text("карты: уже"), false);
        }
        let Some(packet) = self.wire.build(wire::CARDS, &(preset as u32).to_le_bytes()) else {
            return (self.text("карты: пакет C_CHANGE_CARD_PRESET неизвестен в этой версии"), true);
        };
        let reply = self.wait(Some(Reply::Cards(preset)), 2500);
        self.send(Out::Packet(packet));
        if reply.await {
            return (self.text("карты: ок"), false);
        }
        (self.fill("карты: сервер не подтвердил набор {n}", &[("n", &(preset + 1))]), true)
    }
    /// Calls the servants that aren't out yet.
    async fn apply_servants(self: &Arc<Self>, saved: &[Value], delay: u64) -> Said {
        let away: Vec<_> = saved.iter().filter(|servant| !self.is_out(&servant["dbid"])).collect();
        if away.is_empty() {
            return (self.text("помощник: уже"), false);
        }
        let (mut called, mut failed) = (0, Vec::new());
        for servant in away {
            let dbid = servant["dbid"].as_str().unwrap_or("");
            let id = int(&servant["id"]).unwrap_or(0);
            let counter = {
                let mut state = self.state();
                state.servant_counter = state.servant_counter.wrapping_add(1);
                state.servant_counter
            };
            let Some(packet) = self.wire.servant(counter, id as u32, dbid.parse().unwrap_or(0)) else {
                return (self.text("помощник: пакет C_REQUEST_SPAWN_SERVANT неизвестен в этой версии"), true);
            };
            let reply = self.wait(Some(Reply::Servant(dbid.to_owned())), 3000);
            self.send(Out::Packet(packet));
            if reply.await {
                called += 1;
            } else {
                let name = servant["name"].as_str().filter(|name| !name.is_empty());
                failed.push(name.map_or_else(|| id.to_string(), str::to_owned));
            }
            self.sleep(delay).await;
        }
        if failed.is_empty() {
            return (self.fill("помощник: ок ({n})", &[("n", &called)]), false);
        }
        (self.fill("помощник: не вызван {list}", &[("list", &failed.join(", "))]), true)
    }
    /// Calls the servant of the active preset, once after entering the world.
    pub(super) fn summon(self: &Arc<Self>) {
        let data = self.data();
        if !options::on(&data, "enabled") || !options::on(&data, "summonOnLogin") {
            return;
        }
        let this = self.clone();
        self.start(async move {
            this.sleep(2500).await;
            let active = this.me().and_then(|me| this.data()["characters"][&me]["active"].as_str().map(str::to_owned));
            let Some((name, entry)) = active.and_then(|name| this.entry(&name).map(|entry| (name, entry))) else { return };
            let saved = servants(&entry.preset["servants"]);
            let all_out = || saved.iter().all(|servant| this.is_out(&servant["dbid"]));
            if !store::part_on(&entry.preset, "servant") || saved.is_empty() || this.state().busy.is_some() || all_out() {
                return;
            }
            this.busy(true);
            let (report, warn) = this.apply_servants(saved, this.delay()).await;
            let text = this.fill("Вход в игру, пресет «{name}»: {report}", &[("name", &name), ("report", &report)]);
            if this.settings.enabled("chatReports") || warn {
                this.say(text.clone());
            }
            this.busy(false);
            this.report(text, if warn { Level::Warning } else { Level::Good });
        });
    }
    pub(super) fn is_shared(entry: &Entry) -> bool {
        entry.scope == Scope::Shared
    }
}
