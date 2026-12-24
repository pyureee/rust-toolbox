//! The window to set presets up: its frame, the list of presets, and the pieces every page uses.
use super::look::{self, draw_glyph, glyph, icon_color, see_through, u, Glow, Icon, Shadow, Theme, Tile};
use crate::{
    overlay::{self, native, Handle, Pictures, Rect},
    text_field::{TextEvent, TextField},
};
use gpui::{prelude::*, *};
use serde_json::{json, Value};
use std::{cell::{Cell, RefCell}, collections::HashMap, fmt::Display, rc::Rc, sync::Arc, time::Duration};
use toolbox_native::preset_switch::{
    options::{number, on, word},
    text::Language,
    transfer, Action, Level, Preset, Screen, Source, View, PARTS,
};

/// Pages of the menu on the left: name, drawing, title.
const PAGES: [(&str, &str, &str); 7] = [
    ("main", glyph::PRESETS, "Пресеты"),
    ("bar", glyph::BAR, "Панель кнопок"),
    ("look", glyph::LOOK, "Вид кнопок"),
    ("window", glyph::WINDOW, "Окно и язык"),
    ("switch", glyph::SWITCH, "Переключение"),
    ("notify", glyph::NOTIFY, "Уведомления"),
    ("data", glyph::DATA, "Данные"),
];
/// The longest name a preset can have.
const LONGEST_NAME: usize = 24;

struct Toast {
    text: SharedString,
    level: Level,
}
/// A value being dragged.
pub(super) struct Slide {
    pub key: &'static str,
    pub value: i64,
    pub held: bool,
}
pub struct Manager {
    pub(super) screen: Arc<Screen>,
    native: Option<Handle>,
    pinned: Cell<bool>,
    pub(super) pictures: Pictures,
    pub(super) page: &'static str,
    pub(super) focus: FocusHandle,
    new_name: Entity<TextField>,
    pub(super) name: Entity<TextField>,
    /// The preset in the editor.
    pub(super) editing: Option<String>,
    /// The group of icons that is shown. The one after the last is the player's own.
    pub(super) icons: usize,
    /// The parts whose items are listed.
    pub(super) listed: [bool; 7],
    /// The key field: what it says while it waits for a key.
    pub(super) key_focus: FocusHandle,
    pub(super) key_text: Option<String>,
    /// The button that has to be clicked once more.
    asking: Option<(String, Task<()>)>,
    toast: Option<Toast>,
    toast_ends: Task<()>,
    told: u64,
    pub(super) menu: Option<&'static str>,
    pub(super) slide: Option<Slide>,
    pub(super) slide_sent: Option<Task<()>>,
    /// Where the sliders are.
    pub(super) tracks: Rc<RefCell<HashMap<&'static str, Bounds<Pixels>>>>,
    /// The drawing under the mouse, which gets another color.
    hovered: Option<SharedString>,
    scrolls: HashMap<&'static str, ScrollHandle>,
    /// The bar next to a scrolled page: which page, and where the mouse holds it.
    grabbed: Option<(&'static str, Pixels)>,
    place_saved: Task<()>,
    _watching: Vec<Subscription>,
}
struct Tooltip(SharedString);
impl Render for Tooltip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .px(px(8.))
            .py(px(4.))
            .max_w(px(320.))
            .bg(rgb(0x2b2b2b))
            .border_1()
            .border_color(rgb(0x767676))
            .text_color(rgb(0xffffff))
            .font_family("Segoe UI")
            .text_size(px(12.))
            .child(self.0.clone())
    }
}
pub(super) trait Tip: StatefulInteractiveElement + Sized {
    fn tip(self, text: impl Into<SharedString>) -> Self {
        let text = text.into();
        self.tooltip(move |_, cx| cx.new(|_| Tooltip(text.clone())).into())
    }
}
impl<T: StatefulInteractiveElement> Tip for T {}

impl Manager {
    pub fn open(screen: Arc<Screen>, over_game: bool, cx: &mut App) -> anyhow::Result<WindowHandle<Self>> {
        let data = screen.settings.data_shared();
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(None, size(px(640.), px(640.)), cx))),
            titlebar: None,
            window_min_size: Some(size(px(380.), px(420.))),
            show: over_game,
            focus: over_game,
            ..Default::default()
        };

        let closing = screen.clone();
        let handle = cx.open_window(options, |window, cx| {
            window.set_window_title("Preset Switch");
            window.on_window_should_close(cx, move |_, _| {
                closing.send(Action::CloseManager);
                false
            });
            let native = native::handle(window).filter(|_| over_game);
            cx.new(|cx| Self::new(screen, native, window, cx))
        })?;
        if over_game {
            handle.update(cx, |manager, window, cx| {
                manager.come_back(&data, window.scale_factor(), cx);
                manager.stay_on_top();
                manager.tell_if_seen();
                window.activate_window();
            })?;
        }
        Ok(handle)
    }
    fn new(screen: Arc<Screen>, native: Option<Handle>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let new_name = cx.new(|cx| TextField::new("", cx).at_most(LONGEST_NAME));
        let name = cx.new(|cx| TextField::new("", cx).at_most(LONGEST_NAME));
        let key_focus = cx.focus_handle();
        let watching = vec![
            cx.subscribe_in(&new_name, window, |this, _, event, window, cx| match event {
                TextEvent::Changed(_) => cx.notify(),
                TextEvent::Submit => this.save_new(window, cx),
                TextEvent::Cancel => {}
            }),
            cx.subscribe_in(&name, window, |this, _, event, window, cx| match event {
                TextEvent::Changed(_) => cx.notify(),
                TextEvent::Submit => this.close_editor(true, window, cx),
                TextEvent::Cancel => this.close_editor(false, window, cx),
            }),
            cx.on_blur(&key_focus, window, |this, _, cx| {
                this.key_text = None;
                cx.notify();
            }),
            cx.observe_window_bounds(window, |this, _, cx| this.keep_place_soon(cx)),
        ];
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        let mut this = Self {
            screen,
            native,
            pinned: Cell::new(false),
            pictures: Pictures::default(),
            page: "main",
            focus,
            new_name,
            name,
            editing: None,
            icons: 0,
            listed: [false; 7],
            key_focus,
            key_text: None,
            asking: None,
            toast: None,
            toast_ends: Task::ready(()),
            told: 0,
            menu: None,
            slide: None,
            slide_sent: None,
            tracks: Rc::default(),
            hovered: None,
            scrolls: HashMap::new(),
            grabbed: None,
            place_saved: Task::ready(()),
            _watching: watching,
        };
        this.refresh(window, cx);
        this
    }
    pub(super) fn data(&self) -> Arc<Value> {
        self.screen.settings.data_shared()
    }
    pub(super) fn language(&self) -> Language {
        Language::of(self.data()["language"].as_str())
    }
    pub(super) fn text(&self, key: &str) -> SharedString {
        self.language().text(key).to_owned().into()
    }
    pub(super) fn fill(&self, key: &str, values: &[(&str, &dyn Display)]) -> SharedString {
        self.language().fill(key, values).into()
    }
    pub(super) fn set(&self, key: &'static str, value: impl Into<Value>) {
        self.screen.send(Action::Set(key.into(), value.into()));
    }

    /// The mod or its settings have news.
    pub fn refresh(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let view = self.screen.view();
        if self.slide.as_ref().is_some_and(|slide| !slide.held) {
            self.slide = None;
        }
        // The preset is gone or got another name.
        if self.editing.as_ref().is_some_and(|name| !view.presets.iter().any(|preset| preset.name == *name)) {
            self.editing = None;
            self.focus.focus(window, cx);
        }
        let hint = self.text("Имя нового пресета");
        self.new_name.update(cx, |field, _| field.set_placeholder(&hint));
        if let Some(report) = view.report.as_ref().filter(|report| report.number != self.told) {
            self.told = report.number;
            let seconds = number(&self.data(), "gui.toastSeconds").max(0.);
            let longer = if report.level == Level::Good { 1. } else { 2. };
            self.toast(report.text.clone(), report.level, seconds * longer, cx);
        }
        self.stay_on_top();
        cx.notify();
    }
    fn toast(&mut self, text: String, level: Level, seconds: f32, cx: &mut Context<Self>) {
        self.toast = Some(Toast { text: text.into(), level });
        self.toast_ends = if seconds <= 0. {
            Task::ready(())
        } else {
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(Duration::from_secs_f32(seconds)).await;
                let _ = this.update(cx, |this, cx| {
                    this.toast = None;
                    cx.notify();
                });
            })
        };
        cx.notify();
    }
    pub(super) fn complain(&mut self, text: String, cx: &mut Context<Self>) {
        self.toast(text, Level::Error, 8., cx);
    }

    // The window.
    fn stay_on_top(&self) {
        let Some(native) = self.native else { return };
        let wanted = on(&self.data(), "gui.managerOnTop");
        if self.pinned.replace(wanted) != wanted {
            native.raise(wanted);
        }
    }
    /// Only a window that can be seen needs every little change of the game.
    pub fn tell_if_seen(&self) {
        let Some(native) = self.native else { return };
        self.screen.manager_seen(native.is_visible() && native.rect().is_some_and(|rect| rect.w > 0));
    }
    fn come_back(&self, data: &Value, scale: f32, cx: &App) {
        let Some(native) = self.native else { return };
        let pair = |key: &str| Some((data["gui"][key][0].as_f64()? as i32, data["gui"][key][1].as_f64()? as i32));
        let first = (640. * scale) as i32;
        let (w, h) = pair("size").map_or((first, first), |(w, h)| (w.clamp(380, 6000), h.clamp(420, 4000)));
        let (x, y) = pair("position").filter(|place| overlay::is_reachable(*place)).unwrap_or_else(|| overlay::middle((w, h)));
        native.place(Rect { x, y, w, h }, cx);
    }
    fn keep_place_soon(&mut self, cx: &mut Context<Self>) {
        if self.native.is_none() {
            return;
        }
        self.place_saved = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(400)).await;
            let _ = this.update(cx, |this, _| this.keep_place());
        });
    }
    fn keep_place(&self) {
        let Some(place) = self.native.and_then(Handle::rect).filter(|place| place.w >= 100) else { return };
        let _ = self.screen.keep_place("position", json!([place.x, place.y]));
        let _ = self.screen.keep_place("size", json!([place.w, place.h]));
    }
    /// Back to the middle, and to its first size.
    pub fn center(&mut self, scale: f32, cx: &mut Context<Self>) {
        let Some(native) = self.native else { return };
        let (w, h) = ((640. * scale) as i32, (640. * scale) as i32);
        let (x, y) = overlay::middle((w, h));
        native.place(Rect { x, y, w, h }, cx);
    }
    pub fn close(&mut self, window: &mut Window) {
        self.keep_place();
        window.remove_window();
    }

    // Going around.
    pub(super) fn show_page(&mut self, page: &'static str, window: &mut Window, cx: &mut Context<Self>) {
        self.close_editor(true, window, cx);
        if self.page != page {
            self.scrolls.remove("settings");
        }
        (self.page, self.menu) = (page, None);
        cx.notify();
    }
    /// The mod made a copy: show it.
    pub fn edit(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.page = "main";
        self.open_editor(name, window, cx);
    }
    fn save_new(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.new_name.read(cx).text.trim().to_owned();
        if name.is_empty() {
            let focus = self.new_name.read(cx).focus.clone();
            return focus.focus(window, cx);
        }
        self.screen.send(Action::Save(name));
        self.new_name.update(cx, |field, cx| field.set_text(String::new(), cx));
    }
    pub(super) fn import(&self, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: false, prompt: None });
        let screen = self.screen.clone();
        cx.spawn(async move |_, _| {
            if let Ok(Ok(Some(files))) = picked.await {
                files.into_iter().take(1).for_each(|file| screen.send(Action::Import(file)));
            }
        })
        .detach();
    }
    /// One preset, or everything without a name.
    pub(super) fn export(&self, name: Option<String>, cx: &mut Context<Self>) {
        let documents = std::env::var_os("USERPROFILE").map(std::path::PathBuf::from).unwrap_or_default().join("Documents");
        let picked = cx.prompt_for_new_path(&documents, Some(&transfer::file_name(name.as_deref())));
        let screen = self.screen.clone();
        cx.spawn(async move |_, _| {
            if let Ok(Ok(Some(mut file))) = picked.await {
                if file.extension().is_none() {
                    file.set_extension("json");
                }
                screen.send(Action::Export(name, file));
            }
        })
        .detach();
    }

    // Pieces.
    pub(super) fn small(&self, id: impl Into<ElementId>, label: SharedString, theme: &Theme) -> Stateful<Div> {
        self.small_in(id, label, theme, false)
    }
    /// The same, red under the mouse if it is `bad`.
    fn small_in(&self, id: impl Into<ElementId>, label: SharedString, theme: &Theme, bad: bool) -> Stateful<Div> {
        let Theme { accent, bad: red, .. } = *theme;
        div()
            .id(id)
            .flex()
            .flex_none()
            .items_center()
            .gap(u(5.))
            .px(u(9.))
            .py(u(3.))
            .rounded(u(5.))
            .border_1()
            .border_color(rgb(theme.line))
            .bg(rgb(theme.bg2))
            .text_color(rgb(theme.text))
            .text_size(u(12.))
            .whitespace_nowrap()
            .cursor_pointer()
            .hover(move |button| if bad { button.border_color(rgb(red)).text_color(rgb(red)) } else { button.border_color(rgb(accent)) })
            .when(!label.is_empty(), |button| button.child(label))
    }
    pub(super) fn primary(&self, id: &'static str, label: SharedString, able: bool, theme: &Theme) -> Stateful<Div> {
        div()
            .id(id)
            .debug_selector(|| id.into())
            .flex_none()
            .px(u(12.))
            .py(u(6.))
            .rounded(u(6.))
            .bg(rgb(theme.accent))
            .text_color(rgb(0xffffff))
            .whitespace_nowrap()
            .map(|button| if able { button.cursor_pointer().hover(|button| button.opacity(0.9)) } else { button.opacity(0.5) })
            .child(label)
    }
    /// Does it at the second click, if the player wants to be asked.
    pub(super) fn careful(
        &self,
        id: &'static str,
        [label, sure]: [&str; 2],
        danger: bool,
        theme: &Theme,
        action: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let asking = self.asking.as_ref().is_some_and(|(asking, _)| asking == id);
        let bad = theme.bad;
        self.small_in(id, self.text(if asking { sure } else { label }), theme, danger)
            .debug_selector(|| id.into())
            .when(asking, |button| button.border_color(rgb(bad)).text_color(rgb(bad)))
            .on_click(cx.listener(move |this, _, window, cx| {
                let asked = this.asking.take().is_some_and(|(asking, _)| asking == id);
                if asked || !on(&this.data(), "gui.confirmDelete") {
                    action(this, window, cx);
                } else {
                    let forget = cx.spawn(async move |this, cx| {
                        cx.background_executor().timer(Duration::from_millis(2500)).await;
                        let _ = this.update(cx, |this, cx| {
                            this.asking = None;
                            cx.notify();
                        });
                    });
                    this.asking = Some((id.into(), forget));
                }
                cx.notify();
            }))
    }
    pub(super) fn switch(&self, id: impl Into<SharedString>, on: bool, theme: &Theme) -> Stateful<Div> {
        let id = id.into();
        let (back, line, knob, at) =
            if on { (theme.accent, theme.accent, 0xffffff, 18.) } else { (theme.bg3, theme.line, theme.muted, 2.) };
        let name = id.to_string();
        div()
            .id(id)
            .debug_selector(move || name)
            .flex_none()
            .relative()
            .w(u(36.))
            .h(u(20.))
            .rounded_full()
            .bg(rgb(back))
            .border_1()
            .border_color(rgb(line))
            .cursor_pointer()
            .child(div().absolute().top(u(2.)).left(u(at)).size(u(14.)).rounded_full().bg(rgb(knob)))
    }
    /// A drawing to click, gray until the mouse is over it.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn drawing(
        &mut self,
        id: impl Into<SharedString>,
        shapes: &'static str,
        tip: &str,
        lit: bool,
        theme: &Theme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let id = id.into();
        let hovered = self.hovered.as_ref() == Some(&id);
        let danger = id == "close";
        let ink = match (lit, hovered) {
            (true, false) => theme.gold,
            (_, true) if danger => 0xffffff,
            (_, true) => theme.text,
            _ => theme.muted,
        };
        let (name, mine) = (id.to_string(), id.clone());
        div()
            .id(id)
            .debug_selector(move || name)
            .flex_none()
            .w(u(28.))
            .h(u(26.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(u(5.))
            .cursor_pointer()
            .when(hovered, |button| button.bg(rgb(if danger { 0xb23a30 } else { theme.bg3 })))
            .child(draw_glyph(shapes, ink, 15., &mut self.pictures, window, cx))
            .tip(self.text(tip))
            .on_hover(self.hovers(mine, cx))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
    }
    pub(super) fn hovers(&self, id: SharedString, cx: &mut Context<Self>) -> Box<dyn Fn(&bool, &mut Window, &mut App)> {
        Box::new(cx.listener(move |this, inside: &bool, _, cx| {
            if *inside {
                this.hovered = Some(id.clone());
            } else if this.hovered.as_ref() == Some(&id) {
                this.hovered = None;
            }
            cx.notify();
        }))
    }
    pub(super) fn is_hovered(&self, id: &str) -> bool {
        self.hovered.as_ref().is_some_and(|hovered| hovered == id)
    }
    pub(super) fn input(&self, field: &Entity<TextField>, theme: &Theme, window: &Window, cx: &App) -> Div {
        let focused = field.read(cx).focus.is_focused(window);
        div()
            .flex_1()
            .min_w_0()
            .px(u(9.))
            .py(u(4.))
            .rounded(u(6.))
            .border_1()
            .border_color(rgb(if focused { theme.accent } else { theme.line }))
            .bg(rgb(theme.bg))
            .overflow_hidden()
            .child(field.clone())
    }
    /// Something taller than the window, with a bar to scroll it.
    pub(super) fn scrolled(&mut self, id: &'static str, content: Div, theme: &Theme, cx: &mut Context<Self>) -> Div {
        const THUMB: f32 = 40.;
        let scroll = self.scrolls.entry(id).or_default().clone();
        let (line, seen) = (theme.line, scroll.clone());
        let rail = canvas(
            |_, _, _| (),
            move |bounds, _, window, _| {
                let (max, height) = (f32::from(seen.max_offset().y), f32::from(bounds.size.height));
                if max <= 0. || height <= THUMB {
                    return;
                }
                let top = (height - THUMB) * (f32::from(-seen.offset().y) / max).clamp(0., 1.);
                let thumb = Bounds::new(point(bounds.left(), bounds.top() + px(top)), size(bounds.size.width, px(THUMB)));
                window.paint_quad(fill(thumb, rgb(line)).corner_radii(px(4.)));
            },
        );
        div()
            .relative()
            .flex_1()
            .min_h_0()
            .child(div().id(id).size_full().overflow_y_scroll().track_scroll(&scroll).child(content))
            .child(
                div()
                    .id(SharedString::from(format!("{id} rail")))
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .right_0()
                    .w(px(8.))
                    .child(rail.size_full())
                    .on_mouse_down(MouseButton::Left, cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                        this.grabbed = Some((id, px(THUMB / 2.)));
                        this.scroll_to(event.position.y, cx);
                        cx.stop_propagation();
                    })),
            )
    }
    fn scroll_to(&mut self, y: Pixels, cx: &mut Context<Self>) {
        let Some((id, grab)) = self.grabbed else { return };
        let Some(scroll) = self.scrolls.get(id) else { return };
        let (bounds, max) = (scroll.bounds(), scroll.max_offset().y);
        let part = f32::from(y - bounds.top() - grab) / f32::from(bounds.size.height - px(40.)).max(1.);
        scroll.set_offset(point(px(0.), -max * part.clamp(0., 1.)));
        cx.notify();
    }

    // The list of presets.
    fn now(&self, view: &View, theme: &Theme) -> impl IntoElement {
        let active: Vec<_> = view.presets.iter().filter(|preset| preset.active).map(|preset| preset.name.as_str()).collect();
        let (value, known) = if view.busy {
            (self.text("Переключение…"), true)
        } else if !active.is_empty() {
            (active.join(", ").into(), true)
        } else if view.character.is_some() {
            (self.text("Не совпадает ни с одним пресетом"), false)
        } else {
            (self.text("Нет персонажа"), false)
        };
        let value = div().min_w_0().child(value).map(|value| {
            if known {
                value.text_size(u(17.)).font_weight(FontWeight::SEMIBOLD).text_color(rgb(theme.gold))
            } else {
                value.text_color(rgb(theme.muted))
            }
        });
        let value = if view.busy { look::pulse("now", 1., value) } else { value.into_any_element() };
        let detail = view.character.is_some().then(|| {
            let now = &view.current;
            let count = |number: Option<usize>| number.map_or("?".to_owned(), |number| number.to_string());
            let cards = now.card_preset.map_or("?".into(), |preset| self.fill("набор {n}", &[("n", &(preset + 1))]));
            let parts = [
                self.fill("Экипировка {n}", &[("n", &count(now.equip))]),
                self.fill("Карты: {cards}", &[("cards", &cards)]),
                self.fill("Таланты {page}", &[("page", &self.talents(now.talents))]),
                self.fill("Символы {n}", &[("n", &count(now.crests))]),
                self.fill("Улучшения {n}", &[("n", &count(now.polish))]),
            ];
            div().mt(u(2.)).text_size(u(11.5)).text_color(rgb(theme.muted)).child(parts.join(" · "))
        });
        let alerts = self.alerts(view).into_iter().map(|(text, bad)| {
            let color = if bad { theme.bad } else { theme.warn };
            div().px(u(8.)).py(u(4.)).rounded(u(5.)).bg(see_through(color, 0.14)).text_color(rgb(color)).text_size(u(12.)).child(text)
        });
        let alerts: Vec<_> = alerts.collect();
        div()
            .bg(rgb(theme.bg2))
            .border_1()
            .border_color(rgb(theme.line))
            .rounded(u(9.))
            .px(u(12.))
            .py(u(8.))
            .child(div().flex().items_baseline().gap(u(10.)).child(self.heading("Сейчас", theme)).child(value))
            .children(detail)
            .when(!alerts.is_empty(), |now| now.child(div().mt(u(6.)).flex().flex_col().gap(u(4.)).children(alerts)))
    }
    fn alerts(&self, view: &View) -> Vec<(SharedString, bool)> {
        let data = self.data();
        let mut alerts = Vec::new();
        if view.in_combat && on(&data, "blockInCombat") {
            alerts.push((self.text("В бою: переключение недоступно."), true));
        }
        if view.interacting {
            let how = word(&data, "crestsWhenBusy");
            let text = self.text(match how {
                "skip" => "символы не будут сменены",
                "abort" => "сменить символы нельзя, закройте его",
                _ => "символы будут переставлены по одному (медленнее)",
            });
            alerts.push((self.fill("Открыто окно взаимодействия (NPC, банк, торговля, крафт…): {how}.", &[("how", &text)]), how == "abort"));
        }
        if !view.taken_keys.is_empty() {
            let keys = view.taken_keys.join(", ");
            alerts.push((self.fill("Не удалось занять клавиши: {list}. Их перехватила другая программа.", &[("list", &keys)]), true));
        }
        alerts
    }
    pub(super) fn talents(&self, page: Option<i64>) -> SharedString {
        page.map_or("?".into(), |page| self.fill("стр. {n}", &[("n", &(page + 1))]))
    }
    /// A small title in capital letters.
    pub(super) fn heading(&self, key: &str, theme: &Theme) -> Div {
        div().flex_none().text_size(u(11.)).text_color(rgb(theme.muted)).child(self.text(key).to_uppercase())
    }
    /// What a preset would switch, in the order of the original: the part and its text.
    fn contents(&self, preset: &Preset) -> Vec<(usize, SharedString)> {
        let count = |key: &str, number: Option<usize>| number.map(|number| self.fill(key, &[("n", &number)]));
        let some = |number: usize| (number > 0).then_some(number);
        let servants: Vec<_> = preset.servants.iter().map(|servant| servant.name.as_str()).collect();
        [
            (0, count("Экипировка {n}", preset.equip.as_ref().map(Vec::len))),
            (1, count("Костюмы {n}", some(preset.costume.len()))),
            (3, preset.card_preset.map(|cards| self.fill("Карты: набор {n}", &[("n", &(cards + 1))]))),
            (2, some(servants.len()).map(|_| self.fill("Помощник: {name}", &[("name", &servants.join(", "))]))),
            (4, preset.talents.map(|page| self.fill("Таланты {page}", &[("page", &self.talents(Some(page)))]))),
            (5, count("Символы {n}", preset.crests)),
            (6, count("Улучшения {n}", preset.polish)),
        ]
        .into_iter()
        .filter_map(|(part, text)| Some((part, text?)))
        .collect()
    }
    fn chip(&self, preset: &Preset, part: usize, text: SharedString, theme: &Theme, cx: &mut Context<Self>) -> impl IntoElement {
        let on = preset.parts[part];
        let (mark, color) = match preset.matches[part].filter(|_| on) {
            Some(true) => (" ✓", theme.ok),
            Some(false) => (" ✗", theme.bad),
            None => ("", theme.muted),
        };
        let (name, id) = (preset.name.clone(), format!("chip {} {}", preset.name, PARTS[part]));
        let selector = id.clone();
        div()
            .id(SharedString::from(id))
            .debug_selector(move || selector)
            .px(u(7.))
            .py(u(1.))
            .rounded(u(10.))
            .border_1()
            .border_color(rgb(theme.bg3))
            .bg(rgb(theme.bg3))
            .text_size(u(11.))
            .text_color(rgb(color))
            .whitespace_nowrap()
            .cursor_pointer()
            .hover(|chip| chip.border_color(rgb(theme.accent)))
            .when(!on, |chip| chip.line_through().opacity(0.6))
            .child(format!("{text}{mark}"))
            .tip(self.text(if on { "Нажмите, чтобы не переключать это" } else { "Не переключается. Нажмите, чтобы включить" }))
            .on_click(cx.listener(move |this, _, _, _| this.set_part(&name, part, !on)))
    }
    pub(super) fn set_part(&self, name: &str, part: usize, on: bool) {
        self.screen.send(Action::Update(name.to_owned(), json!({"parts":{PARTS[part]:on}})));
    }
    fn card(&mut self, preset: &Preset, view: &View, data: &Value, theme: &Theme, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let name = preset.name.clone();
        let blocked = view.busy || view.in_combat && on(data, "blockInCombat");
        let id = SharedString::from(format!("big {name}"));
        let hovered = self.is_hovered(&id) && !blocked;
        let tile = Tile {
            size: 60.,
            radius: 10.,
            back: Some([(theme.bg3, 1.), (theme.bg, 1.)]),
            border: Some(if hovered { theme.accent } else { theme.line }),
            border_width: 1.,
            glow: hovered.then_some(Glow { color: theme.accent, spread: 10., alpha: 0.35 }),
            icon_size: 36.,
            icon_glow: None,
            shadow: Shadow::None,
        };
        let color = icon_color(preset);
        let color = if color.is_empty() { format!("#{:06x}", theme.accent) } else { color.to_owned() };
        let picture = tile.draw(&Icon::new(&preset.icon, data, color), false, &mut self.pictures, window, cx);
        let mut tip = self.fill("Включить «{name}»", &[("name", &name)]).to_string();
        if !preset.hotkey.is_empty() {
            tip += &format!(" ({})", preset.hotkey);
        }
        let (apply, selector) = (name.clone(), id.to_string());
        let big = div()
            .id(id.clone())
            .debug_selector(move || selector)
            .flex_none()
            .child(picture)
            .tip(tip)
            .on_hover(self.hovers(id, cx))
            .map(|big| {
                if blocked {
                    return big.opacity(0.5);
                }
                big.cursor_pointer().on_click(cx.listener(move |this, _, _, _| {
                    this.screen.send(Action::Apply(apply.clone(), Source::Manager));
                }))
            });
        let tag = |id: String, text: SharedString, tip: Option<&str>| {
            div()
                .id(SharedString::from(id))
                .px(u(6.))
                .rounded(u(4.))
                .border_1()
                .border_color(rgb(theme.line))
                .text_size(u(11.))
                .text_color(rgb(theme.muted))
                .whitespace_nowrap()
                .child(text)
                .when_some(tip, |tag, tip| tag.tip(self.text(tip)))
        };
        let open = name.clone();
        let title = div()
            .id(SharedString::from(format!("name {name}")))
            .debug_selector({
                let name = name.clone();
                move || format!("name {name}")
            })
            .max_w_full()
            .truncate()
            .text_size(u(15.))
            .font_weight(FontWeight::SEMIBOLD)
            .cursor_pointer()
            .hover(|title| title.text_color(rgb(theme.accent)))
            .child(name.clone())
            .tip(self.text("Настроить пресет"))
            .on_click(cx.listener(move |this, _, window, cx| this.open_editor(&open, window, cx)));
        let head = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(u(6.))
            .child(title)
            .when(preset.active, |head| {
                head.child(tag(format!("active {name}"), self.text("включён"), None).bg(rgb(theme.gold)).border_color(rgb(theme.gold)).text_color(rgb(0x1b1405)))
            })
            .when(!preset.hotkey.is_empty(), |head| {
                head.child(tag(format!("key {name}"), preset.hotkey.clone().into(), Some("Горячая клавиша")).font_family("Consolas"))
            })
            .when(!preset.on_bar, |head| {
                head.child(tag(format!("hidden {name}"), self.text("не на панели"), Some("Не показывается на панели кнопок")).border_dashed())
            })
            .when(preset.scope == toolbox_native::preset_switch::Scope::Shared, |head| {
                let shared = tag(format!("shared {name}"), self.text("общий"), Some("Общий пресет: кнопка есть у всех персонажей"));
                head.child(shared.text_color(rgb(theme.accent)).border_color(rgb(theme.accent)))
            });
        let chips: Vec<_> = self.contents(preset).into_iter().map(|(part, text)| self.chip(preset, part, text, theme, cx).into_any_element()).collect();
        let save = name.clone();
        let unsaved = preset.unsaved.then(|| {
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(u(8.))
                .text_size(u(11.5))
                .text_color(rgb(theme.warn))
                .child(div().max_w_full().child(self.text("Для этого персонажа ещё не сохранён: настройте всё в игре и сохраните.")))
                .child(
                    self.small(SharedString::from(format!("save {name}")), self.text("Сохранить для персонажа"), theme)
                        .on_click(cx.listener(move |this, _, _, _| this.screen.send(Action::Save(save.clone())))),
                )
        });
        let missing = (!preset.missing.is_empty()).then(|| {
            div()
                .id(SharedString::from(format!("missing {name}")))
                .text_size(u(11.5))
                .text_color(rgb(theme.warn))
                .child(self.fill("Нужно выучить: {list}", &[("list", &preset.missing.join(", "))]))
                .tip(self.text("Один раз переключите это в игре вручную, и мод запомнит"))
        });
        let open = name.clone();
        let edit = self
            .drawing(format!("edit {name}"), glyph::PENCIL, "Настроить пресет", false, theme, window, cx)
            .on_click(cx.listener(move |this, _, window, cx| this.open_editor(&open, window, cx)));
        div()
            .flex()
            .items_center()
            .gap(u(10.))
            .p(u(8.))
            .bg(rgb(theme.bg2))
            .rounded(u(9.))
            .border_1()
            .border_color(rgb(if preset.active { theme.gold } else { theme.line }))
            .child(big)
            .child(div().flex_1().min_w_0().flex().flex_col().gap(u(4.)).child(head).child(div().flex().flex_wrap().gap(u(4.)).children(chips)).children(unsaved).children(missing))
            .child(div().self_start().child(edit))
    }
    fn presets(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let (view, data) = (self.screen.view(), self.data());
        let theme = Theme::of(&data);
        let able = view.character.is_some();
        let new = div()
            .flex()
            .items_center()
            .gap(u(6.))
            .child(self.input(&self.new_name.clone(), &theme, window, cx))
            .child(
                self.primary("save new", self.text("+ Сохранить текущее"), able, &theme)
                    .tip(self.text("Запомнить всё, что сейчас надето и выбрано в игре, как новый пресет"))
                    .when(able, |button| button.on_click(cx.listener(|this, _, window, cx| this.save_new(window, cx)))),
            )
            .child(
                self.small("import", self.text("Из файла…"), &theme)
                    .py(u(6.))
                    .tip(self.text("Загрузить пресеты из файла: резервную копию или пресет, которым с вами поделились"))
                    .on_click(cx.listener(|this, _, _, cx| this.import(cx))),
            );
        let empty = if !able {
            Some("Зайдите на персонажа.")
        } else if view.presets.is_empty() {
            Some("Пресетов пока нет. Настройте в игре экипировку, символы, таланты и улучшения умений, впишите имя выше (например, tank) и нажмите «Сохранить текущее».")
        } else {
            None
        };
        let empty = empty.map(|text| {
            div()
                .py(u(16.))
                .px(u(8.))
                .border_1()
                .border_dashed()
                .border_color(rgb(theme.line))
                .rounded(u(9.))
                .text_center()
                .text_color(rgb(theme.muted))
                .child(self.text(text))
        });
        let cards: Vec<_> = view.presets.iter().map(|preset| self.card(preset, &view, &data, &theme, window, cx).into_any_element()).collect();
        let legend = (!cards.is_empty()).then(|| {
            let piece = |key: &str| self.text(key);
            let (first, same, other) = (piece("Плашки:"), piece("совпадает с тем, что сейчас в игре,"), piece("отличается,"));
            let (struck, rest) = (piece("зачёркнуто"), piece("— не переключается. Нажатие на плашку включает или отключает эту часть."));
            let text = format!("{first} ✓ {same} ✗ {other} {struck} {rest}");
            let at = |part: &str| text.find(part).map(|start| start..start + part.len());
            let ink = |color: u32| HighlightStyle { color: Some(rgb(color).into()), font_weight: Some(FontWeight::BOLD), ..Default::default() };
            let line = HighlightStyle { strikethrough: Some(StrikethroughStyle { thickness: px(1.), color: None }), ..Default::default() };
            let marks: Vec<_> = [(at("✓"), ink(theme.ok)), (at("✗"), ink(theme.bad)), (at(&struck), line)]
                .into_iter()
                .filter_map(|(at, style)| Some((at?, style)))
                .collect();
            div().mt(u(2.)).mx(u(2.)).text_size(u(11.5)).text_color(rgb(theme.muted)).child(StyledText::new(text).with_highlights(marks))
        });
        let content = div()
            .flex()
            .flex_col()
            .gap(u(10.))
            .pt(u(12.))
            .px(u(14.))
            .pb(u(70.))
            .child(self.now(&view, &theme))
            .child(new)
            .child(div().flex().flex_col().gap(u(8.)).children(empty).children(cards))
            .children(legend);
        self.scrolled("presets", content, &theme, cx)
    }

    // The frame.
    fn title_bar(&mut self, theme: &Theme, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (view, data, windows) = (self.screen.view(), self.data(), self.screen.windows());
        let pinned = on(&data, "gui.managerOnTop");
        let bar = self
            .drawing("toggle bar", glyph::BAR, "Панель кнопок: показать или скрыть", windows.bar, theme, window, cx)
            .on_click(cx.listener(|this, _, _, _| this.screen.send(Action::ToggleBar)));
        let pin = self
            .drawing("pin", glyph::PIN, "Окно управления поверх всех окон", pinned, theme, window, cx)
            .on_click(cx.listener(move |this, _, _, _| this.set("gui.managerOnTop", !pinned)));
        let minimize = self
            .drawing("minimize", glyph::MINIMIZE, "Свернуть", false, theme, window, cx)
            .on_click(|_, window, _| window.minimize_window());
        let close = self
            .drawing("close", glyph::CLOSE, "Закрыть (открыть снова: /8 preset gui)", false, theme, window, cx)
            .on_click(cx.listener(|this, _, _, _| this.screen.send(Action::CloseManager)));
        div()
            .flex_none()
            .h(u(34.))
            .flex()
            .items_center()
            .justify_between()
            .pl(u(10.))
            .pr(u(4.))
            .bg(linear_gradient(180., linear_color_stop(rgb(theme.bar.0), 0.), linear_color_stop(rgb(theme.bar.1), 1.)))
            .border_b_1()
            .border_color(rgb(theme.line))
            .on_mouse_down(MouseButton::Left, |_, window, _| {
                let _ = crate::launcher_window::start_drag(window);
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(u(7.))
                    .min_w_0()
                    .child(draw_glyph(glyph::SHIELD, theme.gold, 17., &mut self.pictures, window, cx))
                    .child(div().flex_none().font_weight(FontWeight::SEMIBOLD).child("Preset Switch"))
                    .children(view.character.as_ref().map(|name| div().truncate().text_color(rgb(theme.muted)).child(format!("· {name}")))),
            )
            .child(div().flex().flex_none().gap(u(1.)).child(bar).child(pin).child(minimize).child(close))
    }
    fn side(&mut self, narrow: bool, theme: &Theme, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut side = div()
            .flex_none()
            .w(u(if narrow { 50. } else { 172. }))
            .flex()
            .flex_col()
            .gap(u(2.))
            .pt(u(10.))
            .pb(u(8.))
            .px(u(if narrow { 5. } else { 8. }))
            .bg(rgb(theme.bg2))
            .border_r_1()
            .border_color(rgb(theme.line));
        for (page, shapes, title) in PAGES {
            let here = self.page == page;
            let hovered = self.is_hovered(page);
            let ink = if here { theme.accent } else if hovered { theme.text } else { theme.muted };
            let long = self.text(if page == "data" { "Данные и справка" } else { title });
            let button = div()
                .id(page)
                .debug_selector(move || format!("page {page}"))
                .relative()
                .flex()
                .items_center()
                .when(narrow, |button| button.justify_center())
                .gap(u(10.))
                .py(u(7.))
                .px(u(if narrow { 0. } else { 9. }))
                .rounded(u(7.))
                .cursor_pointer()
                .text_color(rgb(if here || hovered { theme.text } else { theme.muted }))
                .when(here, |button| {
                    let edge = if narrow { -5. } else { -8. };
                    button
                        .bg(see_through(theme.accent, 0.14))
                        .child(div().absolute().left(u(edge)).top(u(7.)).bottom(u(7.)).w(u(3.)).rounded_r(u(3.)).bg(rgb(theme.accent)))
                })
                .when(hovered && !here, |button| button.bg(rgb(theme.bg3)))
                .child(draw_glyph(shapes, ink, 18., &mut self.pictures, window, cx))
                .when(!narrow, |button| button.child(div().truncate().child(self.text(title))))
                .tip(long)
                .on_hover(self.hovers(page.into(), cx))
                .on_click(cx.listener(move |this, _, window, cx| this.show_page(page, window, cx)));
            side = side.child(button);
            if page == "main" {
                side = side.child(if narrow {
                    div().h(u(10.))
                } else {
                    div().mt(u(12.)).mb(u(4.)).mx(u(9.)).text_size(u(10.5)).text_color(rgb(theme.muted)).opacity(0.8).child(self.text("Настройки").to_uppercase())
                });
            }
        }
        let version = format!("Preset Switch {}", toolbox_native::preset_switch::MOD_VERSION);
        side.child(div().flex_1())
            .when(!narrow, |side| side.child(div().text_center().text_size(u(10.5)).text_color(rgb(theme.muted)).child(version)))
    }
    /// The result of the last switch, on the free part of the menu.
    fn draw_toast(&self, narrow: bool, theme: &Theme, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let toast = self.toast.as_ref()?;
        let edge = match toast.level {
            Level::Good => theme.ok,
            Level::Warning => theme.warn,
            Level::Error => theme.bad,
        };
        Some(
            div()
                .id("toast")
                .debug_selector(|| "toast".into())
                .absolute()
                .map(|box_| if narrow { box_.left(u(58.)).right(u(8.)).top(u(40.)) } else { box_.left(u(8.)).w(u(156.)).bottom(u(34.)) })
                .occlude()
                .flex()
                .overflow_hidden()
                .rounded(u(8.))
                .border_1()
                .border_color(rgb(theme.line))
                .bg(rgb(theme.bg3))
                .shadow_lg()
                .cursor_pointer()
                .child(div().flex_none().w(u(4.)).bg(rgb(edge)))
                .child(div().flex_1().min_w_0().py(u(8.)).pl(u(8.)).text_size(u(12.5)).child(toast.text.clone()))
                .child(div().flex_none().pt(u(4.)).px(u(9.)).text_size(u(15.)).text_color(rgb(theme.muted)).child("×"))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.toast = None;
                    cx.notify();
                })),
        )
    }
    #[cfg(all(feature = "ui-verify", feature = "shinra-preview"))]
    pub fn preview(&mut self, page: &str, scroll: f32, window: &mut Window, cx: &mut Context<Self>) {
        let side = |name: &str| std::env::var(name).ok().and_then(|side| side.parse().ok()).unwrap_or(640.);
        window.resize(size(px(side("OVERLAY_WIDTH")), px(side("OVERLAY_HEIGHT"))));
        match page.strip_prefix("edit:") {
            Some(name) => self.edit(name, window, cx),
            None => {
                if let Some((page, ..)) = PAGES.iter().find(|(name, ..)| *name == page) {
                    self.show_page(page, window, cx);
                }
            }
        }
        // The page has to be drawn once before it can be scrolled.
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(200)).await;
            let _ = this.update(cx, |this, cx| {
                for scroll_handle in this.scrolls.values() {
                    scroll_handle.set_offset(point(px(0.), px(-scroll)));
                }
                cx.notify();
            });
        })
        .detach();
    }
}

impl Render for Manager {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let data = self.data();
        let theme = Theme::of(&data);
        let zoom = look::zoom(&data);
        window.set_rem_size(px(16. * zoom));
        self.pictures.next_frame(window, cx);
        let narrow = f32::from(window.viewport_size().width) / zoom < 560.;
        let title = self.title_bar(&theme, window, cx).into_any_element();
        let side = self.side(narrow, &theme, window, cx).into_any_element();
        let content = if self.page != "main" {
            self.settings(window, cx).into_any_element()
        } else if self.editing.is_some() {
            self.editor(narrow, window, cx).into_any_element()
        } else {
            self.presets(window, cx).into_any_element()
        };
        div()
            .id("manager")
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .overflow_hidden()
            .bg(rgb(theme.bg))
            .text_color(rgb(theme.text))
            .font_family("Segoe UI")
            .text_size(u(13.))
            .line_height(relative(1.4))
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" && this.editing.is_some() && !this.key_focus.is_focused(window) {
                    this.close_editor(true, window, cx);
                }
            }))
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| {
                if event.pressed_button == Some(MouseButton::Left) {
                    this.scroll_to(event.position.y, cx);
                    this.slide_to(event.position.x, cx);
                } else {
                    this.grabbed = None;
                    this.slide_ends(cx);
                }
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(|this, _, _, cx| {
                this.grabbed = None;
                this.slide_ends(cx);
            }))
            .child(title)
            .child(div().flex_1().min_h_0().flex().child(side).child(div().flex_1().min_w_0().h_full().flex().flex_col().child(content)))
            .children(self.draw_toast(narrow, &theme, cx))
    }
}
