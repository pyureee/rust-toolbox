//! The pages with settings.
use super::{
    look::{self, bar_button, color, see_through, u, State, Theme, THEMES},
    manager::{Manager, Slide, Tip},
};
use gpui::{prelude::*, *};
use serde_json::Value;
use std::{f32::consts::TAU, fmt::Write, time::Duration};
use toolbox_native::preset_switch::{
    options::{number, on, read, word},
    text::LANGUAGES,
    Action, Preset,
};

enum Kind {
    Switch,
    /// Least, most, step and unit.
    Range(i64, i64, i64, &'static str),
    /// Values with their names.
    Choice(&'static [(&'static str, &'static str)]),
    Menu(&'static [(&'static str, &'static str)]),
    /// The colors to pick from, and what no color means.
    Color(&'static [&'static str; 10], &'static str),
    Theme,
    Language,
}
struct Row {
    key: &'static str,
    title: &'static str,
    hint: &'static str,
    kind: Kind,
}
/// A box of settings with a title, or none.
type Group = (&'static str, &'static [Row]);

const DARK: &[&str; 10] = &["", "#000000", "#0d1726", "#1a2d4d", "#26292f", "#3a1a1a", "#14301f", "#2d1f3d", "#4a3a12", "#ffffff"];
const BRIGHT: &[&str; 10] = &["", "#ffffff", "#e0b44c", "#ffd34d", "#4fb3ff", "#6fe0a0", "#ff7a6b", "#ff8ad8", "#b78cff", "#000000"];

const fn row(key: &'static str, kind: Kind, title: &'static str, hint: &'static str) -> Row {
    Row { key, title, hint, kind }
}
use Kind::*;
const BAR: &[Group] = &[
    ("", &[
        row("gui.barOnLogin", Switch, "Показывать при входе в игру", "Скрыть и вернуть: кнопка панели в заголовке или /8 preset bar"),
        row("gui.barOnTop", Switch, "Поверх всех окон", "Игра должна быть в режиме «Окно» или «Окно без рамки»"),
        row("gui.barNoFocus", Switch, "Не забирать фокус у игры", "После нажатия на кнопку игра остаётся активной. Панель перезапустится"),
        row("gui.hideUnfocused", Switch, "Скрывать, когда игра неактивна", "Панель исчезает, если вы переключились в другое окно или свернули игру, и появляется, когда вы вернётесь"),
        row("gui.barLocked", Switch, "Закрепить панель", "Панель нельзя сдвинуть мышью. Также: замок на панели или /8 preset lock"),
    ]),
    ("", &[
        row("gui.transparentBg", Switch, "Прозрачная панель", "Над игрой видны только кнопки. Панель перезапустится"),
        row("gui.opacity", Range(30, 100, 5, "%"), "Непрозрачность", ""),
        row("gui.idleOpacity", Range(15, 100, 5, "%"), "Когда курсор не над панелью", "Панель становится прозрачнее, пока вы играете"),
    ]),
];
const LOOK: &[Group] = &[
    ("Форма", &[
        row("gui.iconSize", Range(32, 96, 4, " px"), "Размер кнопок", ""),
        row("gui.iconPadding", Range(-1, 30, 1, " px"), "Отступ иконки от края", "Внутренний отступ от иконки до рамки кнопки"),
        row("gui.iconShadow", Switch, "Тень иконки", "Тёмная тень под иконкой, чтобы она читалась на светлом фоне игры"),
        row("gui.radius", Range(0, 30, 1, " px"), "Скругление углов", ""),
        row("gui.labels", Switch, "Подписи под кнопками", ""),
        row("gui.layout", Choice(&[("row", "В строку"), ("column", "В столбец")]), "Расположение", ""),
    ]),
    ("Обычная кнопка", &[
        row("gui.iconColor", Color(BRIGHT, "Цвет пресета"), "Цвет иконки", "Радуга — цвет, выбранный в редакторе пресета"),
        row("gui.buttonBg", Switch, "Фон", "Плитка под иконкой"),
        row("gui.buttonBgColor", Color(DARK, "По теме"), "Цвет фона", "Радуга — цвет темы"),
        row("gui.buttonBgOpacity", Range(0, 100, 5, "%"), "Непрозрачность фона", ""),
        row("gui.buttonBorder", Switch, "Рамка", ""),
        row("gui.borderColor", Color(BRIGHT, "По теме"), "Цвет рамки", "Радуга — цвет темы"),
        row("gui.borderWidth", Range(1, 4, 1, " px"), "Толщина рамки", ""),
        row("gui.normalGlow", Choice(&[("off", "Нет"), ("hover", "При наведении"), ("always", "Всегда")]), "Свечение", "Ореол вокруг кнопки. Без фона и рамки светится сама иконка"),
        row("gui.glowColor", Color(BRIGHT, "Цвет темы"), "Цвет свечения", "Радуга — цвет темы"),
    ]),
    ("Включённый пресет", &[
        row("gui.activeIconColor", Color(BRIGHT, "Цвет пресета"), "Цвет иконки", "Радуга — цвет, выбранный в редакторе пресета"),
        row("gui.activeButtonBg", Switch, "Фон", "Настраивается отдельно от обычной кнопки: например, обычные без фона, а включённый пресет — на плитке"),
        row("gui.activeBgColor", Color(DARK, "По теме"), "Цвет фона", "Радуга — цвет темы"),
        row("gui.activeBgOpacity", Range(0, 100, 5, "%"), "Непрозрачность фона", ""),
        row("gui.activeButtonBorder", Switch, "Рамка", ""),
        row("gui.activeBorderColor", Color(BRIGHT, "Золотой"), "Цвет рамки", "Радуга — золотой цвет темы"),
        row("gui.activeBorderWidth", Range(1, 4, 1, " px"), "Толщина рамки", ""),
        row("gui.activeGlow", Switch, "Свечение", "Ореол вокруг кнопки. Без фона и рамки светится сама иконка"),
        row("gui.activeGlowColor", Color(BRIGHT, "Золотой"), "Цвет свечения", "Радуга — золотой цвет темы"),
    ]),
];
const WINDOW: &[Group] = &[("", &[
    row("gui.managerOnLogin", Switch, "Открывать при входе в игру", "Открыть вручную: ⚙ на панели или /8 preset gui"),
    row("gui.managerOnTop", Switch, "Поверх всех окон", ""),
    row("gui.zoom", Range(70, 150, 5, "%"), "Масштаб интерфейса", "Для панели и окна управления"),
    row("gui.theme", Kind::Theme, "Тема", ""),
    row("language", Language, "Язык", "Language"),
])];
const SWITCHING: &[Group] = &[("", &[
    row("blockInCombat", Switch, "Не переключать в бою", ""),
    row("crestsWhenBusy", Menu(&[("single", "По одному"), ("skip", "Не трогать символы"), ("abort", "Отменить переключение")]), "Если открыто окно взаимодействия", "NPC, банк, торговля, крафт: сервер не меняет весь набор символов сразу"),
    row("delay", Range(200, 1500, 50, " мс"), "Пауза между пакетами", "Больше — надёжнее, меньше — быстрее"),
    row("summonOnLogin", Switch, "Вызывать помощника при входе в игру", "Помощник последнего включённого пресета. Если другой мод (например, auto-pet) уже вызвал его, повторно не вызывается"),
    row("hotkeysEnabled", Switch, "Горячие клавиши пресетов", "Назначаются в редакторе пресета (✎)"),
])];
const NOTIFY: &[Group] = &[("", &[
    row("gui.toastSeconds", Range(0, 30, 1, " с"), "Показывать результат", ""),
    row("chatReports", Switch, "Дублировать результат в чат", ""),
    row("gui.confirmDelete", Switch, "Подтверждать удаление и перезапись", ""),
])];
/// The look a new file starts with, for the button that brings it back.
const RESET: [&str; 24] = [
    "gui.iconSize", "gui.iconPadding", "gui.iconShadow", "gui.radius", "gui.labels", "gui.layout", "gui.iconColor", "gui.buttonBg",
    "gui.buttonBgColor", "gui.buttonBgOpacity", "gui.buttonBorder", "gui.borderColor", "gui.borderWidth", "gui.activeIconColor",
    "gui.activeBgColor", "gui.activeBorderColor", "gui.activeButtonBg", "gui.activeBgOpacity", "gui.activeButtonBorder",
    "gui.activeBorderWidth", "gui.normalGlow", "gui.glowColor", "gui.activeGlow", "gui.activeGlowColor",
];
/// Every setting the pages have, for tests.
#[cfg(all(test, feature = "ui-verify"))]
pub(super) fn keys() -> Vec<&'static str> {
    [BAR, LOOK, WINDOW, SWITCHING, NOTIFY].concat_keys()
}
#[cfg(all(test, feature = "ui-verify"))]
trait Keys {
    fn concat_keys(&self) -> Vec<&'static str>;
}
#[cfg(all(test, feature = "ui-verify"))]
impl<const N: usize> Keys for [&'static [Group]; N] {
    fn concat_keys(&self) -> Vec<&'static str> {
        self.iter().flat_map(|page| page.iter()).flat_map(|(_, rows)| rows.iter()).map(|row| row.key).collect()
    }
}

/// Settings that mean nothing while another one is off.
fn is_needed(key: &str, data: &Value) -> bool {
    match key {
        "gui.buttonBgColor" | "gui.buttonBgOpacity" => on(data, "gui.buttonBg"),
        "gui.borderColor" | "gui.borderWidth" => on(data, "gui.buttonBorder"),
        "gui.glowColor" => word(data, "gui.normalGlow") != "off",
        "gui.activeBgColor" | "gui.activeBgOpacity" => on(data, "gui.activeButtonBg"),
        "gui.activeBorderColor" | "gui.activeBorderWidth" => on(data, "gui.activeButtonBorder"),
        "gui.activeGlowColor" => on(data, "gui.activeGlow"),
        _ => true,
    }
}
/// All colors in a circle: the preset's or theme's own color.
fn rainbow() -> String {
    const COLORS: [u32; 7] = [0x5aa9ff, 0x6fe0a0, 0xe0b44c, 0xff8a4c, 0xff8ad8, 0xb78cff, 0x5aa9ff];
    let mut svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="40" viewBox="-20 -20 40 40"><clipPath id="round"><circle r="20"/></clipPath><g clip-path="url(#round)">"#.to_owned();
    for step in 0..72 {
        let part = step as f32 / 12.;
        let (from, to, mix) = (COLORS[part as usize], COLORS[part as usize + 1], part.fract());
        let byte = |shift: u32| {
            let at = |color: u32| (color >> shift & 255) as f32;
            (at(from) + (at(to) - at(from)) * mix) as u32
        };
        let point = |step: f32| {
            let angle = step / 72. * TAU;
            (30. * angle.sin(), -30. * angle.cos())
        };
        let ((x1, y1), (x2, y2)) = (point(step as f32), point(step as f32 + 1.2));
        let _ = write!(svg, r##"<path d="M0 0L{x1} {y1}L{x2} {y2}Z" fill="#{:02x}{:02x}{:02x}"/>"##, byte(16), byte(8), byte(0));
    }
    svg + "</g></svg>"
}

impl Manager {
    pub(super) fn choices(&self, theme: &Theme) -> Div {
        div().flex().flex_none().rounded(u(6.)).border_1().border_color(rgb(theme.line)).overflow_hidden()
    }
    pub(super) fn choice(&self, id: String, title: &str, here: bool, theme: &Theme) -> Stateful<Div> {
        let name = id.clone();
        div()
            .id(SharedString::from(id))
            .debug_selector(move || name)
            .px(u(10.))
            .py(u(3.))
            .text_size(u(12.))
            .text_color(rgb(if here { 0xffffff } else { theme.muted }))
            .when(here, |choice| choice.bg(rgb(theme.accent)))
            .whitespace_nowrap()
            .cursor_pointer()
            .child(self.text(title))
    }
    /// A round button in a color, or in all of them for no color.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn swatch(&mut self, id: String, hex: &str, chosen: bool, size: f32, theme: &Theme, window: &Window, cx: &App) -> Stateful<Div> {
        let scale = f32::from(window.rem_size()) / 16. * window.scale_factor();
        let all = color(hex).is_none().then(|| self.pictures.get("rainbow".into(), scale, rainbow, cx)).flatten();
        let name = id.clone();
        div()
            .id(SharedString::from(id))
            .debug_selector(move || name)
            .flex_none()
            .size(u(size + 4.))
            .m(u(-2.))
            .p(u(2.))
            .rounded_full()
            .cursor_pointer()
            .when(chosen, |ring| ring.bg(rgb(theme.accent)))
            .child(
                div()
                    .relative()
                    .size_full()
                    .rounded_full()
                    .border_2()
                    .border_color(rgb(if chosen { theme.text } else { theme.line }))
                    .when_some(color(hex), |dot, color| dot.bg(rgb(color)))
                    .children(all.map(|picture| img(picture).size_full().rounded_full())),
            )
    }

    // Sliders.
    fn slide_value(&self, key: &str, data: &Value) -> i64 {
        self.slide.as_ref().filter(|slide| slide.key == key).map_or(number(data, key) as i64, |slide| slide.value)
    }
    pub(super) fn slide_to(&mut self, x: Pixels, cx: &mut Context<Self>) {
        let Some(slide) = self.slide.as_mut().filter(|slide| slide.held) else { return };
        let Some(track) = self.tracks.borrow().get(slide.key).copied() else { return };
        let rows = [BAR, LOOK, WINDOW, SWITCHING, NOTIFY].into_iter().flatten().flat_map(|(_, rows)| rows.iter());
        let Some(Range(low, high, step, _)) = rows.filter(|row| row.key == slide.key).map(|row| &row.kind).next() else { return };
        // The knob's middle can't reach the ends of the track.
        let knob = track.size.height / 2.;
        let part = f32::from(x - track.left() - knob) / f32::from(track.size.width - knob * 2.).max(1.);
        let steps = ((high - low) as f32 * part.clamp(0., 1.) / *step as f32).round() as i64;
        let value = (low + steps * step).min(*high);
        if value == slide.value {
            return;
        }
        slide.value = value;
        if self.slide_sent.is_none() {
            self.slide_sent = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(Duration::from_millis(60)).await;
                let _ = this.update(cx, |this, _| {
                    this.slide_sent = None;
                    if let Some(Slide { key, value, .. }) = this.slide {
                        this.set(key, value);
                    }
                });
            }));
        }
        cx.notify();
    }
    pub(super) fn slide_ends(&mut self, cx: &mut Context<Self>) {
        let Some(slide) = self.slide.as_mut().filter(|slide| slide.held) else { return };
        slide.held = false;
        let (key, value) = (slide.key, slide.value);
        self.slide_sent = None;
        self.set(key, value);
        cx.notify();
    }
    fn slider(&self, key: &'static str, (low, high): (i64, i64), unit: &str, data: &Value, theme: &Theme, cx: &mut Context<Self>) -> impl IntoElement {
        let value = self.slide_value(key, data);
        let part = ((value - low) as f32 / (high - low) as f32).clamp(0., 1.);
        let text = match (key, value) {
            ("gui.toastSeconds", 0) => self.text("не скрывать"),
            (_, ..0) => self.text("авто"),
            _ => format!("{value}{}", if unit.starts_with(' ') && unit != " px" { self.text(unit) } else { unit.to_owned().into() }).into(),
        };
        let tracks = self.tracks.clone();
        let measure = canvas(
            move |bounds, _, _| {
                tracks.borrow_mut().insert(key, bounds);
            },
            |_, _, _, _| (),
        );
        const LONG: f32 = 120.;
        const KNOB: f32 = 16.;
        let at = (LONG - KNOB) * part;
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(u(8.))
            .child(
                div()
                    .id(key)
                    .debug_selector(move || key.into())
                    .relative()
                    .w(u(LONG))
                    .h(u(KNOB))
                    .cursor_pointer()
                    .child(measure.absolute().size_full())
                    .child(div().absolute().top(u(5.)).left_0().w_full().h(u(6.)).rounded_full().border_1().border_color(rgb(theme.line)).bg(rgb(theme.bg3)))
                    .child(div().absolute().top(u(5.)).left_0().w(u(at + KNOB / 2.)).h(u(6.)).rounded_full().bg(rgb(theme.accent)))
                    .child(div().absolute().top_0().left(u(at)).size(u(KNOB)).rounded_full().bg(rgb(theme.accent)))
                    .on_mouse_down(MouseButton::Left, cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                        this.slide = Some(Slide { key, value: this.slide_value(key, &this.data()), held: true });
                        this.slide_to(event.position.x, cx);
                        cx.stop_propagation();
                    })),
            )
            .child(div().min_w(u(58.)).flex().justify_end().text_size(u(12.)).text_color(rgb(theme.muted)).whitespace_nowrap().child(text))
    }

    fn own_color(&self, key: &'static str, window: &Window, cx: &mut Context<Self>) {
        let Ok(owner) = crate::launcher_window::handle(window) else { return };
        let now = color(word(&self.data(), key)).unwrap_or(0);
        cx.spawn(async move |this, cx| {
            let picked = cx.background_executor().spawn(async move { crate::launcher_window::choose_color(owner, now) }).await;
            let _ = this.update(cx, |this, cx| match picked {
                Ok(Some(color)) => this.set(key, format!("#{color:06x}")),
                Ok(None) => {}
                Err(error) => this.complain(format!("{error:#}"), cx),
            });
        })
        .detach();
    }
    fn colors(&mut self, key: &'static str, choices: &'static [&'static str; 10], none: &str, data: &Value, theme: &Theme, window: &Window, cx: &mut Context<Self>) -> Div {
        let value = word(data, key).to_owned();
        let mut dots = div().flex().flex_wrap().justify_end().gap(u(5.));
        for hex in choices {
            let tip = if hex.is_empty() { self.text(none) } else { SharedString::from(*hex) };
            let dot = self
                .swatch(format!("{key} {hex}"), hex, value == *hex, 22., theme, window, cx)
                .tip(tip)
                .on_click(cx.listener(move |this, _, _, _| this.set(key, *hex)));
            dots = dots.child(dot);
        }
        let own = !choices.contains(&value.as_str());
        dots.child(
            div()
                .id(SharedString::from(format!("{key} own")))
                .flex_none()
                .w(u(30.))
                .h(u(24.))
                .rounded(u(6.))
                .border_2()
                .border_color(rgb(if own { theme.accent } else { theme.line }))
                .bg(rgb(color(&value).unwrap_or(0)))
                .cursor_pointer()
                .tip(self.text("Свой цвет"))
                .on_click(cx.listener(move |this, _, window, cx| this.own_color(key, window, cx))),
        )
    }
    fn menu(&self, key: &'static str, choices: &[(&'static str, SharedString)], data: &Value, theme: &Theme, cx: &mut Context<Self>) -> impl IntoElement {
        let value = word(data, key).to_owned();
        let shown = choices.iter().find(|(name, _)| *name == value).map(|(_, title)| title.clone()).unwrap_or_default();
        let list = (self.menu == Some(key)).then(|| {
            let items = choices.iter().map(|(name, title)| {
                let (name, here) = (*name, *name == value);
                div()
                    .id(SharedString::from(format!("{key} {name}")))
                    .debug_selector(move || format!("{key} {name}"))
                    .px(u(8.))
                    .py(u(3.))
                    .whitespace_nowrap()
                    .cursor_pointer()
                    .when(here, |item| item.text_color(rgb(theme.accent)))
                    .hover(|item| item.bg(rgb(theme.bg3)))
                    .child(title.clone())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.menu = None;
                        this.set(key, name);
                        cx.notify();
                    }))
            });
            let list = div()
                .absolute()
                .top(u(28.))
                .right_0()
                .occlude()
                .py(u(3.))
                .rounded(u(5.))
                .border_1()
                .border_color(rgb(theme.line))
                .bg(rgb(theme.bg))
                .shadow_lg()
                .children(items.collect::<Vec<_>>())
                .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                    this.menu = None;
                    cx.notify();
                }));
            deferred(list).with_priority(1)
        });
        div()
            .relative()
            .flex_none()
            .child(
                div()
                    .id(key)
                    .debug_selector(move || key.into())
                    .flex()
                    .items_center()
                    .gap(u(8.))
                    .px(u(8.))
                    .py(u(3.))
                    .rounded(u(5.))
                    .border_1()
                    .border_color(rgb(theme.line))
                    .bg(rgb(theme.bg))
                    .whitespace_nowrap()
                    .cursor_pointer()
                    .child(shown)
                    .child(div().text_size(u(9.)).text_color(rgb(theme.muted)).child("▼"))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.menu = if this.menu == Some(key) { None } else { Some(key) };
                        cx.notify();
                    })),
            )
            .children(list)
    }
    fn control(&mut self, row: &'static Row, data: &Value, theme: &Theme, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let key = row.key;
        match &row.kind {
            Switch => {
                let on = on(data, key);
                self.switch(key, on, theme).on_click(cx.listener(move |this, _, _, _| this.set(key, !on))).into_any_element()
            }
            Range(low, high, _, unit) => self.slider(key, (*low, *high), unit, data, theme, cx).into_any_element(),
            Choice(choices) => {
                let value = word(data, key);
                let choices = choices.iter().map(|(name, title)| {
                    self.choice(format!("{key} {name}"), title, value == *name, theme).on_click(cx.listener(move |this, _, _, _| this.set(key, *name)))
                });
                self.choices(theme).children(choices.collect::<Vec<_>>()).into_any_element()
            }
            Menu(choices) => {
                let choices: Vec<_> = choices.iter().map(|(name, title)| (*name, self.text(title))).collect();
                self.menu(key, &choices, data, theme, cx).into_any_element()
            }
            Language => self.menu(key, &LANGUAGES.map(|(code, name)| (code, name.into())), data, theme, cx).into_any_element(),
            Color(choices, none) => self.colors(key, choices, none, data, theme, window, cx).into_any_element(),
            Kind::Theme => {
                let value = word(data, key);
                let dots = THEMES.map(|(name, color, title)| {
                    let here = value == name;
                    div()
                        .id(SharedString::from(format!("theme {name}")))
                        .debug_selector(move || format!("theme {name}"))
                        .size(u(26.))
                        .m(u(-2.))
                        .p(u(2.))
                        .rounded_full()
                        .cursor_pointer()
                        .when(here, |ring| ring.bg(see_through(theme.gold, 0.4)))
                        .child(div().size_full().rounded_full().border_2().border_color(rgb(if here { theme.gold } else { theme.line })).bg(rgb(color)))
                        .tip(self.text(title))
                        .on_click(cx.listener(move |this, _, _, _| this.set("gui.theme", name)))
                });
                div().flex().flex_none().gap(u(6.)).children(dots).into_any_element()
            }
        }
    }
    fn row(&self, title: SharedString, hint: Option<SharedString>, first: bool, stacked: bool, theme: &Theme, control: AnyElement) -> Div {
        let text = div()
            .min_w_0()
            .when(!stacked, |text| text.flex_1())
            .flex()
            .flex_col()
            .child(title)
            .children(hint.map(|hint| div().text_size(u(11.)).text_color(rgb(theme.muted)).child(hint)));
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap(u(12.))
            .when(stacked, |row| row.flex_wrap())
            .py(u(7.))
            .when(!first, |row| row.border_t_1().border_color(see_through(theme.line, 0.55)))
            .child(text)
            .child(if stacked { div().ml_auto().child(control).into_any_element() } else { control })
    }
    fn group(&self, title: &str, theme: &Theme) -> Div {
        div()
            .px(u(12.))
            .py(u(4.))
            .mb(u(10.))
            .rounded(u(9.))
            .border_1()
            .border_color(rgb(theme.line))
            .bg(rgb(theme.bg2))
            .when(!title.is_empty(), |group| group.child(self.heading(title, theme).font_weight(FontWeight::SEMIBOLD).mt(u(8.)).mb(u(2.))))
    }
    fn groups(&mut self, groups: &'static [Group], data: &Value, theme: &Theme, window: &Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut drawn = Vec::new();
        for (title, rows) in groups {
            let mut group = self.group(title, theme);
            for (index, row) in rows.iter().filter(|row| is_needed(row.key, data)).enumerate() {
                let control = self.control(row, data, theme, window, cx);
                let hint = (!row.hint.is_empty()).then(|| self.text(row.hint));
                let stacked = matches!(row.kind, Color(..)) || row.key == "gui.normalGlow";
                group = group.child(self.row(self.text(row.title), hint, index == 0, stacked, theme, control));
            }
            drawn.push(group.into_any_element());
        }
        drawn
    }
    pub(super) fn settings(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let data = self.data();
        let theme = Theme::of(&data);
        let (title, about, groups) = match self.page {
            "bar" => ("Панель кнопок", "Где и когда видна панель с кнопками пресетов. Она показывается только на персонаже, на экране выбора персонажа её нет.", BAR),
            "look" => ("Вид кнопок", "Изменения сразу видны в примере ниже и на панели.", LOOK),
            "window" => ("Окно и язык", "Это окно, тема оформления и язык интерфейса.", WINDOW),
            "switch" => ("Переключение", "Как мод переключает пресеты.", SWITCHING),
            "notify" => ("Уведомления", "Сообщения о результате переключения.", NOTIFY),
            _ => ("Данные и справка", "Что мод запомнил и как устроены наборы символов.", &[] as &[Group]),
        };
        let mut content = self.groups(groups, &data, &theme, window, cx);
        if self.page == "data" {
            content = self.data_page(&data, &theme, cx);
        }
        let preview = (self.page == "look").then(|| self.preview_look(&data, &theme, window, cx));
        if self.page == "look" {
            let reset = self.careful(
                "reset look",
                ["Вернуть вид по умолчанию", "Точно вернуть?"],
                false,
                &theme,
                |this, _, _| {
                    let first = toolbox_native::preset_switch::options::defaults();
                    for key in RESET {
                        this.set(key, read(&first, key).clone());
                    }
                },
                cx,
            );
            content.push(div().flex().justify_end().px(u(2.)).child(reset).into_any_element());
        }
        let head = div()
            .flex_none()
            .pt(u(12.))
            .px(u(14.))
            .child(div().mt(u(2.)).mb(u(2.)).text_size(u(17.)).font_weight(FontWeight::SEMIBOLD).child(self.text(title)))
            .child(div().mb(u(12.)).text_size(u(12.)).text_color(rgb(theme.muted)).child(self.text(about)))
            .children(preview);
        let content = self.scrolled("settings", div().px(u(14.)).pb(u(70.)).children(content), &theme, cx);
        div().size_full().flex().flex_col().child(head).child(content)
    }
    /// The first presets the way the bar shows them, over something like the game.
    fn preview_look(&mut self, data: &Value, theme: &Theme, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let view = self.screen.view();
        let mut presets: Vec<Preset> = view.presets.iter().filter(|preset| preset.on_bar).take(4).cloned().collect();
        if presets.is_empty() {
            let sample = |(name, icon): (&str, &str)| Preset { name: name.into(), icon: icon.into(), ..Default::default() };
            presets = [("tank", "shield"), ("dd", "sword"), ("heal", "heal")].map(sample).to_vec();
        }
        if !presets.iter().any(|preset| preset.active) {
            presets[0].active = true;
        }
        let clear = on(data, "gui.transparentBg");
        let mut bar = look::row_of_buttons(data).flex_wrap().justify_center().p(u(12.));
        for preset in &presets {
            let id = SharedString::from(format!("sample {}", preset.name));
            let state = State { hovered: self.is_hovered(&id), see_through: clear, ..State::default() };
            let button = bar_button(preset, data, state, &mut self.pictures, window, cx);
            bar = bar.child(button.id(id.clone()).on_hover(self.hovers(id, cx)));
        }
        div()
            .flex_none()
            .mb(u(10.))
            .min_h(u(96.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(u(9.))
            .border_1()
            .border_color(rgb(theme.line))
            .overflow_hidden()
            .bg(linear_gradient(135., linear_color_stop(rgb(0x3c4a34), 0.), linear_color_stop(rgb(0x3a3029), 1.)))
            .child(bar.when(!clear, |bar| bar.bg(rgb(theme.bg)).rounded(u(8.)).m(u(10.))))
    }
    fn data_page(&mut self, data: &Value, theme: &Theme, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let learned = self.screen.view().learned;
        let known = |yes: bool| if yes { self.text(" (+шаблон)") } else { SharedString::default() };
        let learned = self.fill(
            "страниц талантов: {ep}{ept}, опций улучшения: {polish}{pt}",
            &[("ep", &learned.pages), ("ept", &known(learned.page_template)), ("polish", &learned.polish), ("pt", &known(learned.polish_template))],
        );
        let button = |this: &Self, id: &'static str, title: &str| this.small(id, this.text(title), theme).debug_selector(|| id.into());
        let forget = self.careful("forget", ["Забыть", "Точно?"], true, theme, |this, _, _| this.screen.send(Action::Forget), cx);
        let center = button(self, "center", "Сбросить").on_click(cx.listener(|this, _, _, _| this.screen.send(Action::Center)));
        let backup = button(self, "backup", "Сохранить…").on_click(cx.listener(|this, _, _, cx| this.export(None, cx)));
        let import = button(self, "import backup", "Загрузить…").on_click(cx.listener(|this, _, _, cx| this.import(cx)));
        let test = button(self, "test bar", "Проверить").on_click(cx.listener(|this, _, _, _| this.screen.send(Action::TestBar)));
        let again = button(self, "new bar", "Пересоздать").on_click(cx.listener(|this, _, _, _| this.screen.send(Action::NewBar)));
        let debug = on(data, "gui.barDebug");
        let debug = self.switch("gui.barDebug", debug, theme).on_click(cx.listener(move |this, _, _, _| this.set("gui.barDebug", !debug)));
        let line = |title: &str, hint: &str, first: bool, control: AnyElement| {
            self.row(self.text(title), (!hint.is_empty()).then(|| self.text(hint)), first, false, theme, control)
        };
        let paragraph = |key: &str| div().my(u(6.)).child(self.text(key));
        vec![
            self.group("", theme)
                .child(self.row(self.text("Выученные пакеты"), Some(learned), true, false, theme, forget.into_any_element()))
                .child(line("Положение, размер и прозрачность окон", "", false, center.into_any_element()))
                .into_any_element(),
            self.group("Резервная копия и перенос", theme)
                .child(line("Сохранить резервную копию", "Все пресеты всех персонажей, общие пресеты, свои иконки и выученные пакеты — в один файл. Подходит для переноса на другой компьютер. Также: /8 preset backup", true, backup.into_any_element()))
                .child(line("Загрузить из файла", "Резервную копию или пресет, которым с вами поделились. Существующие пресеты не меняются: если имя занято, новый получит суффикс -2. Также: /8 preset import имя_файла", false, import.into_any_element()))
                .child(div().pb(u(8.)).text_size(u(11.5)).text_color(rgb(theme.muted)).child(self.text("Поделиться одним пресетом: редактор пресета → «В файл». У другого персонажа экипировка, костюмы и помощник из такого файла не переносятся — они привязаны к предметам владельца.")))
                .into_any_element(),
            self.group("Отладка панели кнопок", theme)
                .child(line("Журнал отладки панели", "Пишет события панели в файл bar-debug.log в папке мода и показывает на панели строку состояния: часы идут каждую секунду, пока панель жива. Также: /8 preset bardebug", true, debug.into_any_element()))
                .child(line("Проверить панель", "Снимок окна панели и самопроверка страницы — в чат и в журнал. Также: /8 preset bartest", false, test.into_any_element()))
                .child(line("Пересоздать панель", "То же, что скрыть и показать её. Также: /8 preset barreset", false, again.into_any_element()))
                .into_any_element(),
            self.group("Символы и «Наборы» 1–5", theme)
                .text_size(u(12.))
                .text_color(rgb(theme.muted))
                .child(paragraph("Номер «Набора» хранит только клиент игры. Сервер получает лишь список символов, поэтому новый список записывается в «Набор», выбранный сейчас."))
                .child(paragraph("Держите выбранным свободный «Набор» (например, 5): мод будет менять только его."))
                .child(paragraph("Если открыто окно взаимодействия (NPC, банк, торговля, крафт), сервер не меняет весь набор сразу. Что делать в этом случае, выбирается в разделе «Переключение»."))
                .into_any_element(),
        ]
    }
}
