//! Everything about one preset: its parts, button, icon, color, key, and who has it.
use super::{
    look::{draw_glyph, glyph, icon_color, see_through, u, Icon, Theme},
    manager::{Manager, Tip},
};
use crate::settings::pressed_key;
use gpui::{prelude::*, *};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use toolbox_native::preset_switch::{
    icons::{COLORS, GROUPS},
    options::on,
    svg, Action, Preset, Scope, PARTS,
};

const PART_NAMES: [&str; 7] = ["Экипировка", "Костюмы", "Помощник", "Карты", "Таланты", "Символы", "Улучшения"];
/// Uploaded pictures may be this big before they are cleaned.
const BIGGEST_FILE: u64 = 1024 * 1024;

/// A pressed key as Preset Switch writes it, such as `Ctrl+Alt+num1`. The error says what to do instead.
pub(super) fn hotkey(key: &str, mut modifiers: Modifiers) -> Result<String, &'static str> {
    const UNKNOWN: &str = "Эта клавиша не поддерживается";
    let windows = std::mem::take(&mut modifiers.platform);
    modifiers.function = false;
    let pressed = pressed_key(key, modifiers).ok_or(UNKNOWN)?;
    let (before, key) = pressed.rsplit_once('+').unwrap_or(("", &pressed));
    let name = match key {
        "pgup" | "pageup" => "PageUp".into(),
        "pgdn" | "pagedown" => "PageDown".into(),
        "numpadadd" => "numadd".into(),
        "numpadsub" => "numsub".into(),
        "numpadmult" => "nummult".into(),
        "numpaddiv" => "numdiv".into(),
        "numpaddot" => "numdec".into(),
        "scrolllock" => "Scrolllock".into(),
        "printscreen" => "PrintScreen".into(),
        "space" | "tab" | "insert" | "delete" | "home" | "end" | "up" | "down" | "left" | "right" | "pause" => {
            key[..1].to_uppercase() + &key[1..]
        }
        _ => match (key.strip_prefix("numpad"), key.strip_prefix('f').map(str::parse::<u32>)) {
            (Some(digit), _) if digit.len() == 1 => format!("num{digit}"),
            (_, Some(Ok(1..=24))) => key.to_uppercase(),
            _ if key.len() == 1 => key.to_uppercase(),
            _ => return Err(UNKNOWN),
        },
    };
    let mut parts: Vec<_> = [("ctrl", "Ctrl"), ("alt", "Alt"), ("shift", "Shift")]
        .into_iter()
        .filter(|(held, _)| before.split('+').any(|part| part == *held))
        .map(|(_, name)| name.to_owned())
        .collect();
    if windows {
        parts.push("Super".into());
    }
    // Alone, a letter could no longer be typed in the game.
    let alone = name.starts_with("num") || name.len() > 1 && name.starts_with('F');
    if parts.is_empty() && !alone {
        return Err("Добавьте Ctrl, Alt или Shift (или F-клавишу)");
    }
    parts.push(name);
    Ok(parts.join("+"))
}
/// A file as a name, a cleaned picture, and whether it has one color.
fn read_icon(path: &Path) -> Result<(String, bool), String> {
    let size = std::fs::metadata(path).map_err(|error| error.to_string())?.len();
    if size > BIGGEST_FILE {
        return Err("Файл больше 1 МБ.".into());
    }
    let text = std::fs::read(path).map_err(|error| error.to_string())?;
    svg::sanitize(&String::from_utf8_lossy(&text)).map_err(str::to_owned)
}

impl Manager {
    fn edited(&self) -> Option<Preset> {
        let name = self.editing.as_ref()?;
        self.screen.view().presets.iter().find(|preset| preset.name == *name).cloned()
    }
    pub(super) fn open_editor(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        let view = self.screen.view();
        let Some(preset) = view.presets.iter().find(|preset| preset.name == name) else { return };
        self.editing = Some(name.to_owned());
        self.key_text = None;
        self.name.update(cx, |field, cx| field.set_text(name.to_owned(), cx));
        if let Some(group) = GROUPS.iter().position(|(_, icons)| icons.iter().any(|(id, ..)| *id == preset.icon)) {
            self.icons = group;
        } else if self.data()["customIcons"].get(&preset.icon).is_some() {
            self.icons = GROUPS.len();
        }
        self.focus.focus(window, cx);
        cx.notify();
    }
    /// Closing keeps a new name, unless it was cancelled.
    pub(super) fn close_editor(&mut self, rename: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(from) = self.editing.take() else { return };
        let to = self.name.read(cx).text.trim().to_owned();
        if rename && !to.is_empty() && to != from {
            self.screen.send(Action::Rename(from, to));
        }
        self.key_text = None;
        self.focus.focus(window, cx);
        cx.notify();
    }
    fn change(&self, value: Value) {
        if let Some(name) = &self.editing {
            self.screen.send(Action::Update(name.clone(), value));
        }
    }
    fn pick_icons(&mut self, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: true, prompt: None });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(files))) = picked.await {
                let _ = this.update(cx, |this, cx| this.add_icons(files, cx));
            }
        })
        .detach();
    }
    pub(super) fn add_icons(&mut self, files: Vec<PathBuf>, cx: &mut Context<Self>) {
        let is_svg = |path: &PathBuf| path.extension().is_some_and(|extension| extension.eq_ignore_ascii_case("svg"));
        let files: Vec<_> = files.into_iter().filter(is_svg).collect();
        if files.is_empty() {
            let text = self.text("Выберите файлы .svg").to_string();
            return self.complain(text, cx);
        }
        let preset = self.editing.clone().filter(|_| files.len() == 1);
        for file in files {
            let name = file.file_name().unwrap_or_default().to_string_lossy().into_owned();
            match read_icon(&file) {
                Ok((svg, tint)) => self.screen.send(Action::AddIcon { name, svg, tint, preset: preset.clone() }),
                Err(error) => {
                    let text = format!("{name}: {}", self.text(&error));
                    self.complain(text, cx);
                }
            }
        }
        self.icons = GROUPS.len();
        cx.notify();
    }

    pub(super) fn editor(&mut self, narrow: bool, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let data = self.data();
        let theme = Theme::of(&data);
        let Some(preset) = self.edited() else { return div() };
        let color = icon_color(&preset).to_owned();
        let preview = Icon::new(&preset.icon, &data, color.clone()).draw(30., &mut self.pictures, window, cx);
        let back = self
            .drawing("back", glyph::BACK, "К списку пресетов", false, &theme, window, cx)
            .on_click(cx.listener(|this, _, window, cx| this.close_editor(true, window, cx)));
        let head = div()
            .flex_none()
            .flex()
            .items_center()
            .gap(u(10.))
            .mx(u(14.))
            .pt(u(12.))
            .pb(u(10.))
            .border_b_1()
            .border_color(rgb(theme.line))
            .child(back)
            .child(
                div()
                    .flex_none()
                    .size(u(46.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(u(9.))
                    .border_1()
                    .border_color(rgb(theme.line))
                    .child(preview),
            )
            .child(self.input(&self.name.clone(), &theme, window, cx).text_size(u(15.)).font_weight(FontWeight::SEMIBOLD));
        let sections = [
            self.parts(&preset, &theme, cx),
            self.key_section(&preset, &data, &theme, window, cx),
            self.icon_section(&preset, &data, &theme, window, cx),
            self.scope_section(&preset, &theme, cx),
        ];
        let content = div().flex().flex_col().gap(u(10.)).px(u(14.)).py(u(10.)).children(sections);
        let accent = theme.accent;
        let content = self
            .scrolled("editor", content, &theme, cx)
            .drag_over::<ExternalPaths>(move |place, _, _, _| place.border_2().border_dashed().border_color(rgb(accent)))
            .on_drop(cx.listener(|this, files: &ExternalPaths, _, cx| this.add_icons(files.paths().to_vec(), cx)));
        let actions = self.actions(&preset, narrow, &theme, window, cx);
        div().size_full().flex().flex_col().child(head).child(content).child(actions)
    }
    fn section(&self, title: &str, theme: &Theme) -> Div {
        div()
            .flex()
            .flex_col()
            .gap(u(6.))
            .px(u(12.))
            .pt(u(8.))
            .pb(u(10.))
            .rounded(u(9.))
            .border_1()
            .border_color(rgb(theme.line))
            .bg(rgb(theme.bg2))
            .child(self.heading(title, theme).mt(u(2.)))
    }
    fn hint(&self, text: SharedString, theme: &Theme) -> Div {
        div().text_size(u(11.5)).text_color(rgb(theme.muted)).child(text)
    }
    /// What a part has saved.
    fn part_info(&self, preset: &Preset, part: usize) -> SharedString {
        let counted = |key: &str, number: usize, none: &str| {
            if number > 0 { self.fill(key, &[("n", &number)]) } else { self.text(none) }
        };
        let known = |key: &str, number: Option<usize>| number.map_or_else(|| self.text("не сохранены"), |number| self.fill(key, &[("n", &number)]));
        match part {
            0 => counted("{n} предм.", preset.equip.as_ref().map_or(0, Vec::len), "не сохранена"),
            1 => counted("{n} предм.", preset.costume.len(), "не сохранены"),
            2 if preset.servants.is_empty() => self.text("не был вызван при сохранении"),
            2 => preset.servants.iter().map(|servant| servant.name.as_str()).collect::<Vec<_>>().join(", ").into(),
            3 => preset.card_preset.map_or_else(|| self.text("не сохранены"), |cards| self.fill("набор {n}", &[("n", &(cards + 1))])),
            4 => preset.talents.map_or_else(|| self.text("не сохранены"), |page| self.talents(Some(page))),
            5 => known("{n} шт.", preset.crests),
            _ => known("{n} опц.", preset.polish),
        }
    }
    fn parts(&mut self, preset: &Preset, theme: &Theme, cx: &mut Context<Self>) -> Div {
        let mut section = self.section("Что переключать", theme);
        for (part, title) in PART_NAMES.into_iter().enumerate() {
            let on = preset.parts[part];
            let (mark, ink) = match preset.matches[part] {
                Some(true) => (" ✓", theme.ok),
                Some(false) => (" ✗", theme.bad),
                None => ("", theme.muted),
            };
            let things = match part {
                0 => preset.equip.as_deref().unwrap_or_default(),
                1 => &preset.costume,
                2 => &preset.servants,
                _ => &[],
            };
            let name = preset.name.clone();
            let open = self.listed[part];
            let row = div()
                .flex()
                .items_center()
                .gap(u(10.))
                .py(u(4.))
                .child(
                    self.switch(format!("part {}", PARTS[part]), on, theme)
                        .on_click(cx.listener(move |this, _, _, _| this.set_part(&name, part, !on))),
                )
                .child(div().flex_none().min_w(u(90.)).child(self.text(title)))
                .child(div().flex_1().min_w_0().text_size(u(12.)).text_color(rgb(ink)).child(format!("{}{mark}", self.part_info(preset, part))))
                .when(!things.is_empty(), |row| {
                    row.child(
                        div()
                            .id(SharedString::from(format!("list {part}")))
                            .debug_selector(move || format!("list {part}"))
                            .flex_none()
                            .text_size(u(12.))
                            .text_color(rgb(theme.accent))
                            .cursor_pointer()
                            .child(self.text(if open { "скрыть" } else { "список" }))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.listed[part] = !this.listed[part];
                                cx.notify();
                            })),
                    )
                });
            section = section.child(row);
            if !open || things.is_empty() {
                continue;
            }
            let things = things.iter().enumerate().map(|(index, thing)| {
                let tip = match (part, thing.here) {
                    (2, true) => "Сейчас рядом",
                    (2, false) => "Сейчас не вызван",
                    (_, true) => "Надет сейчас",
                    (_, false) => "Сейчас не надет",
                };
                div()
                    .id(SharedString::from(format!("thing {part} {index}")))
                    .flex()
                    .gap(u(6.))
                    .text_size(u(12.))
                    .text_color(rgb(theme.muted))
                    .child(div().flex_none().w(u(74.)).child(thing.place.clone()))
                    .child(div().flex_1().min_w_0().truncate().when(thing.here, |name| name.text_color(rgb(theme.text))).child(thing.name.clone()))
                    .child(div().flex_none().w(u(14.)).text_color(rgb(theme.ok)).when(thing.here, |mark| mark.child("✓")))
                    .tip(self.text(tip))
            });
            section = section.child(
                div().ml(u(46.)).mb(u(4.)).pl(u(8.)).border_l_2().border_color(rgb(theme.line)).flex().flex_col().gap(u(1.)).children(things.collect::<Vec<_>>()),
            );
        }
        let hint = self.text("Выключенное мод не трогает при переключении: например, только таланты и улучшения, а экипировку и символы вы меняете сами. Плашки на карточке пресета тоже переключаются нажатием.");
        let overwrite = self.careful(
            "overwrite",
            ["Перезаписать текущим", "Точно перезаписать?"],
            false,
            theme,
            |this, _, _| {
                if let Some(name) = this.editing.clone() {
                    this.screen.send(Action::Save(name));
                }
            },
            cx,
        );
        section.child(self.hint(hint, theme)).child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(u(10.))
                .mt(u(2.))
                .child(overwrite)
                .child(self.hint(self.text("Сохранить сюда то, что сейчас надето и выбрано в игре"), theme)),
        )
    }
    fn key_section(&mut self, preset: &Preset, data: &Value, theme: &Theme, window: &Window, cx: &mut Context<Self>) -> Div {
        let waiting = self.key_focus.is_focused(window);
        let on_bar = preset.on_bar;
        let shown: SharedString = match &self.key_text {
            Some(text) => text.clone().into(),
            None if preset.hotkey.is_empty() => self.text("Нажмите, затем сочетание клавиш"),
            None => preset.hotkey.clone().into(),
        };
        let ink = if waiting {
            theme.gold
        } else if preset.hotkey.is_empty() {
            theme.muted
        } else {
            theme.text
        };
        let field = div()
            .id("key")
            .debug_selector(|| "key".into())
            .track_focus(&self.key_focus)
            .flex_1()
            .min_w_0()
            .px(u(9.))
            .py(u(6.))
            .rounded(u(6.))
            .border_1()
            .border_color(rgb(if waiting { theme.gold } else { theme.line }))
            .bg(rgb(theme.bg))
            .font_family("Consolas")
            .text_color(rgb(ink))
            .truncate()
            .cursor_pointer()
            .child(shown)
            .on_click(cx.listener(|this, _, window, cx| {
                this.key_focus.focus(window, cx);
                this.key_text = Some(this.text("Нажмите сочетание… (Esc — отмена)").to_string());
                cx.notify();
            }))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                cx.stop_propagation();
                let key = &event.keystroke;
                if ["shift", "control", "alt", "platform", "function"].contains(&key.key.as_str()) {
                    return;
                }
                if key.key != "escape" {
                    match hotkey(&key.key, key.modifiers) {
                        Ok(name) => this.change(json!({"hotkey":name})),
                        Err(help) => {
                            this.key_text = Some(this.text(help).to_string());
                            return cx.notify();
                        }
                    }
                }
                this.key_text = None;
                this.focus.focus(window, cx);
                cx.notify();
            }));
        let clear = self
            .small("clear key", self.text("Убрать"), theme)
            .debug_selector(|| "clear key".into())
            .on_click(cx.listener(|this, _, _, _| this.change(json!({"hotkey":""}))));
        let hint = self.text(if on(data, "hotkeysEnabled") {
            "Работает и когда окно свёрнуто. Сочетание перехватывается у всех программ, включая игру, поэтому выбирайте свободное: например, Ctrl+Alt+1 или F9."
        } else {
            "Горячие клавиши выключены в настройках."
        });
        self.section("Кнопка", theme)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(u(10.))
                    .pt(u(2.))
                    .pb(u(4.))
                    .child(self.switch("on bar", on_bar, theme).on_click(cx.listener(move |this, _, _, _| this.change(json!({"showOnBar":!on_bar})))))
                    .child(self.text("Показывать на панели кнопок")),
            )
            .child(div().flex().items_center().gap(u(8.)).child(div().flex_none().child(self.text("Горячая клавиша"))).child(field).child(clear))
            .child(self.hint(hint, theme))
    }
    fn icon_section(&mut self, preset: &Preset, data: &Value, theme: &Theme, window: &Window, cx: &mut Context<Self>) -> Div {
        let custom = data["customIcons"].as_object();
        let own = custom.map_or(0, |icons| icons.len());
        let tabs = (0..=GROUPS.len()).map(|tab| {
            let here = self.icons == tab;
            let name = match GROUPS.get(tab) {
                Some((name, _)) => self.text(name).to_string(),
                None if own > 0 => format!("{} ({own})", self.text("Свои")),
                None => self.text("Свои").to_string(),
            };
            div()
                .id(SharedString::from(format!("icons {tab}")))
                .debug_selector(move || format!("icons {tab}"))
                .px(u(10.))
                .py(u(1.))
                .rounded(u(12.))
                .border_1()
                .border_color(rgb(if here { theme.accent } else { theme.line }))
                .when(here, |tab| tab.bg(rgb(theme.bg3)))
                .text_size(u(12.))
                .text_color(rgb(if here { theme.text } else { theme.muted }))
                .cursor_pointer()
                .child(name)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.icons = tab;
                    cx.notify();
                }))
        });
        let tabs = div().flex().flex_wrap().gap(u(4.)).children(tabs.collect::<Vec<_>>());
        let icons: Vec<(String, SharedString)> = match GROUPS.get(self.icons) {
            Some((_, icons)) => icons.iter().map(|(id, name, _)| ((*id).to_owned(), self.text(name))).collect(),
            None => custom
                .into_iter()
                .flatten()
                .map(|(id, icon)| (id.clone(), icon["name"].as_str().unwrap_or_default().to_owned().into()))
                .collect(),
        };
        let mut grid = div().flex().flex_wrap().gap(u(5.));
        for (id, name) in icons {
            let chosen = id == preset.icon;
            let hover = SharedString::from(format!("icon {id}"));
            let hovered = self.is_hovered(&hover);
            let ink = if chosen {
                theme.gold
            } else if hovered {
                theme.text
            } else {
                theme.muted
            };
            let picture = Icon::new(&id, data, format!("#{ink:06x}")).draw(24., &mut self.pictures, window, cx);
            let selector = hover.to_string();
            grid = grid.child(
                div()
                    .id(hover.clone())
                    .debug_selector(move || selector)
                    .size(u(40.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(u(7.))
                    .border_1()
                    .border_color(rgb(if chosen { theme.gold } else if hovered { theme.accent } else { theme.line }))
                    .bg(rgb(if chosen { theme.bg3 } else { theme.bg }))
                    .cursor_pointer()
                    .child(picture)
                    .tip(name)
                    .on_hover(self.hovers(hover, cx))
                    .on_click(cx.listener(move |this, _, _, _| this.change(json!({"icon":id})))),
            );
        }
        let mine = self.icons == GROUPS.len();
        if mine {
            grid = grid.child(
                div()
                    .id("upload")
                    .debug_selector(|| "upload".into())
                    .size(u(40.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(u(7.))
                    .border_1()
                    .border_dashed()
                    .border_color(rgb(theme.line))
                    .hover(|tile| tile.border_color(rgb(theme.accent)))
                    .text_size(u(22.))
                    .text_color(rgb(theme.accent))
                    .cursor_pointer()
                    .child("+")
                    .tip(self.text("Загрузить SVG-файлы"))
                    .on_click(cx.listener(|this, _, _, cx| this.pick_icons(cx))),
            );
        }
        let tools = custom.and_then(|icons| icons.get(&preset.icon)).filter(|_| mine).map(|icon| {
            let (tint, id) = (toolbox_native::settings::truthy(&icon["tint"]), preset.icon.clone());
            let doomed = id.clone();
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(u(10.))
                .child(div().max_w(u(140.)).truncate().font_weight(FontWeight::SEMIBOLD).child(icon["name"].as_str().unwrap_or_default().to_owned()))
                .child(
                    div()
                        .id("tint")
                        .debug_selector(|| "tint".into())
                        .flex()
                        .items_center()
                        .gap(u(7.))
                        .cursor_pointer()
                        .child(
                            div()
                                .size(u(14.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded(u(3.))
                                .border_1()
                                .border_color(rgb(if tint { theme.accent } else { theme.line }))
                                .bg(rgb(if tint { theme.accent } else { theme.bg }))
                                .text_size(u(10.))
                                .text_color(rgb(0xffffff))
                                .when(tint, |check| check.child("✓")),
                        )
                        .child(self.text("Цвет пресета"))
                        .tip(self.text("Залить иконку цветом пресета. Выключите для многоцветных иконок."))
                        .on_click(cx.listener(move |this, _, _, _| this.screen.send(Action::TintIcon(id.clone(), !tint)))),
                )
                .child(self.careful(
                    "delete icon",
                    ["Удалить иконку", "Удалить?"],
                    true,
                    theme,
                    move |this, _, _| this.screen.send(Action::DeleteIcon(doomed.clone())),
                    cx,
                ))
        });
        let help = mine.then(|| {
            self.hint(self.text("Нажмите «+» или перетащите сюда .svg файлы (до 150 КБ). Скрипты, внешние ссылки и встроенные картинки из файла удаляются. Одноцветные иконки сразу красятся в цвет пресета."), theme)
        });
        let mut colors = div().flex().flex_wrap().gap(u(6.));
        for color in COLORS {
            let tip = if color.is_empty() { self.text("Авто (по иконке)") } else { color.into() };
            let dot = self
                .swatch(format!("color {color}"), color, preset.color == color, 24., theme, window, cx)
                .tip(tip)
                .on_click(cx.listener(move |this, _, _, _| this.change(json!({"color":color}))));
            colors = colors.child(dot);
        }
        self.section("Иконка", theme).child(tabs).child(grid).children(tools).children(help).child(self.heading("Цвет", theme).mt(u(2.))).child(colors)
    }
    fn scope_section(&self, preset: &Preset, theme: &Theme, cx: &mut Context<Self>) -> Div {
        let shared = preset.scope == Scope::Shared;
        let choices = [
            (Scope::Character, "Для персонажа", "Виден только этому персонажу", !shared),
            (Scope::Shared, "Общий", "Кнопка есть у всех персонажей, содержимое каждый сохраняет своё", shared),
        ];
        let choices = choices.map(|(scope, title, tip, here)| {
            self.choice(format!("scope {here_name}", here_name = if scope == Scope::Shared { "shared" } else { "character" }), title, here, theme)
                .tip(self.text(tip))
                .on_click(cx.listener(move |this, _, _, _| {
                    if let Some(name) = this.editing.clone() {
                        this.screen.send(Action::SetScope(name, scope));
                    }
                }))
        });
        let hint = if shared {
            let list = if preset.characters.is_empty() { self.text("нет").to_string() } else { preset.characters.join(", ") };
            self.fill("Общий: имя, иконка, цвет, клавиша и части общие для всех персонажей, а экипировку, символы, таланты и прочее каждый персонаж сохраняет своё. Сохранён у: {list}.", &[("list", &list)])
        } else {
            let me = self.screen.view().character.clone().unwrap_or_default();
            self.fill("Для персонажа: кнопка видна только у {char}.", &[("char", &me)])
        };
        self.section("Для кого", theme).child(div().flex().child(self.choices(theme).children(choices))).child(self.hint(hint, theme))
    }
    fn actions(&mut self, preset: &Preset, narrow: bool, theme: &Theme, window: &Window, cx: &mut Context<Self>) -> Div {
        let name = preset.name.clone();
        let arrow = |id: &'static str, sign: &'static str, tip: &str, down: bool, cx: &mut Context<Self>| {
            let name = name.clone();
            self.small(id, sign.into(), theme)
                .debug_selector(|| id.into())
                .tip(self.text(tip))
                .on_click(cx.listener(move |this, _, _, _| this.screen.send(Action::Move(name.clone(), down))))
        };
        let up = arrow("move up", "↑", "Выше в списке и на панели", false, cx);
        let down = arrow("move down", "↓", "Ниже в списке и на панели", true, cx);
        let drawn = |this: &mut Self, id: &'static str, shapes: &'static str, title: &str, tip: &str, cx: &mut Context<Self>| {
            let picture = draw_glyph(shapes, theme.text, 14., &mut this.pictures, window, cx);
            this.small(id, SharedString::default(), theme)
                .debug_selector(|| id.into())
                .child(picture)
                .when(!narrow, |button| button.child(this.text(title)))
                .tip(this.text(tip))
        };
        let copy = drawn(self, "copy", glyph::COPY, "Копировать", "Создать копию этого пресета рядом с ним, чтобы сделать вариант", cx).on_click(cx.listener(
            |this, _, window, cx| {
                if let Some(name) = this.editing.clone() {
                    this.close_editor(true, window, cx);
                    this.screen.send(Action::Copy(name));
                }
            },
        ));
        let unsaved = preset.unsaved;
        let export = drawn(self, "export", glyph::EXPORT, "В файл", "Сохранить этот пресет в файл, чтобы перенести или поделиться", cx).map(|button| {
            if unsaved {
                return button.opacity(0.45);
            }
            button.on_click(cx.listener(|this, _, _, cx| {
                if let Some(name) = this.editing.clone() {
                    this.export(Some(name), cx);
                }
            }))
        });
        let delete = self.careful(
            "delete",
            ["Удалить", "Удалить?"],
            true,
            theme,
            |this, window, cx| {
                if let Some(name) = this.editing.clone() {
                    this.close_editor(false, window, cx);
                    this.screen.send(Action::Delete(name));
                }
            },
            cx,
        );
        let done = self
            .primary("done", self.text("Готово"), true, theme)
            .on_click(cx.listener(|this, _, window, cx| this.close_editor(true, window, cx)));
        div()
            .flex_none()
            .flex()
            .when(!narrow, |row| row.flex_wrap())
            .items_center()
            .gap(u(6.))
            .mx(u(14.))
            .pt(u(10.))
            .pb(u(12.))
            .border_t_1()
            .border_color(rgb(theme.line))
            .bg(see_through(theme.bg, 1.))
            .child(up)
            .child(down)
            .child(copy)
            .child(export)
            .child(div().flex_1())
            .child(delete)
            .child(done)
    }
}
