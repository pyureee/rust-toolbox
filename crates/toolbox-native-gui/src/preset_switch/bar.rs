//! The bar with a button for every preset, over the game.
use super::look::{self, bar_button, draw_glyph, glyph, see_through, u, State, Theme};
use crate::overlay::{self, tip, Handle, Pictures, Rect, Style};
use gpui::{prelude::*, *};
use serde_json::{json, Value};
use std::{
    collections::VecDeque,
    sync::Arc,
    time::{Duration, Instant},
};
use toolbox_native::preset_switch::{
    options::{number, on},
    text::Language,
    Action, Preset, Screen, Source, View,
};
use toolbox_tcc_gui::{anim::Glide, autosize::auto_size};

#[derive(Clone, Debug, PartialEq)]
enum Target {
    Preset(String),
    /// The text that is there instead of buttons.
    Empty,
    Lock,
    Manager,
    Close,
    Nothing,
}
impl Target {
    fn is_tool(&self) -> bool {
        matches!(self, Self::Lock | Self::Manager | Self::Close)
    }
}
/// The line under the buttons for `preset bardebug`.
#[derive(Default)]
struct Debug {
    on: bool,
    down: u32,
    up: u32,
    acted: u32,
    last: String,
    last_at: Option<Instant>,
    news_at: Option<Instant>,
    ticks: u32,
    queue: VecDeque<String>,
}
pub struct Bar {
    screen: Arc<Screen>,
    native: Option<Handle>,
    pictures: Pictures,
    /// Out of sight while no character is in the world or the game isn't in front.
    hidden: bool,
    game_in_front: bool,
    inside: bool,
    hovered: Option<Target>,
    pressed: Option<(Target, Instant)>,
    drag_from: Option<(i32, i32)>,
    dragging: bool,
    last_act: Option<(Target, Instant)>,
    drawn: (i32, i32),
    opacity: Glide,
    tools: Glide,
    debug: Debug,
    _clock: Task<()>,
}
impl Bar {
    /// `over_game`: a real window that comes and goes. Otherwise it is only for pictures and tests.
    pub fn open(screen: Arc<Screen>, over_game: bool, cx: &mut App) -> anyhow::Result<WindowHandle<Self>> {
        cx.open_window(overlay::popup(), |window, cx| {
            window.set_window_title("Preset Switch");
            let native = overlay::native::handle(window).filter(|_| over_game);
            if let Some(native) = native {
                native.no_system_frame();
            }
            cx.new(|cx| {
                let clock = cx.spawn(async move |bar: WeakEntity<Self>, cx| loop {
                    cx.background_executor().timer(Duration::from_secs(1)).await;
                    if bar.update(cx, |bar, cx| bar.tick(cx)).is_err() {
                        break;
                    }
                });
                let mut bar = Self {
                    screen,
                    native,
                    pictures: Pictures::default(),
                    hidden: true,
                    game_in_front: true,
                    inside: false,
                    hovered: None,
                    pressed: None,
                    drag_from: None,
                    dragging: false,
                    last_act: None,
                    drawn: (0, 0),
                    opacity: Glide::at(1.),
                    tools: Glide::at(0.),
                    debug: Debug::default(),
                    _clock: clock,
                };
                bar.refresh(cx);
                bar
            })
        })
    }
    fn data(&self) -> Arc<Value> {
        self.screen.settings.data_shared()
    }
    fn language(&self) -> Language {
        Language::of(self.data()["language"].as_str())
    }

    /// The mod or its settings have news.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        let data = self.data();
        self.debug.news_at = Some(Instant::now());
        if self.debug.on != on(&data, "gui.barDebug") {
            self.debug.on = !self.debug.on;
            self.event("debug on", cx);
        }
        self.fade();
        self.come_and_go(cx);
        cx.notify();
    }
    fn fade(&mut self) {
        let data = self.data();
        let full = number(&data, "gui.opacity") / 100.;
        let wanted = if self.inside { full } else { full.min(number(&data, "gui.idleOpacity") / 100.) };
        if on(&data, "gui.transparentBg") {
            self.opacity.go(wanted, 150);
        } else {
            self.opacity = Glide::at(wanted);
        }
        self.tools.go(if self.inside { 1. } else { 0. }, 150);
    }
    /// The game went to the front or to the back.
    pub fn game_in_front(&mut self, front: bool, cx: &mut Context<Self>) {
        if self.game_in_front != front {
            self.game_in_front = front;
            self.come_and_go(cx);
        }
    }
    fn come_and_go(&mut self, cx: &mut Context<Self>) {
        let data = self.data();
        self.hidden = !self.screen.in_game() || !(self.game_in_front || !on(&data, "gui.hideUnfocused"));
        if self.hidden {
            tip::hover(None, cx);
        }
        let Some(native) = self.native.filter(|_| self.drawn != (0, 0)) else { return };
        native.style(Style { topmost: on(&data, "gui.barOnTop"), no_focus: on(&data, "gui.barNoFocus"), click_through: false });
        if native.is_visible() == self.hidden {
            native.show(!self.hidden, false);
            self.event(if self.hidden { "visibility hidden" } else { "visibility visible" }, cx);
        }
    }
    /// Takes the size of the buttons.
    fn fit(&mut self, natural: Size<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let scale = window.scale_factor();
        let (w, h) = overlay::pixels(natural, window);
        let wanted = (w.clamp((40. * scale) as i32, (2000. * scale) as i32), h.clamp((30. * scale) as i32, (1500. * scale) as i32));
        if self.drawn == wanted {
            return;
        }
        let first = self.drawn == (0, 0);
        self.drawn = wanted;
        self.event(&format!("resize {}x{}", wanted.0, wanted.1), cx);
        let Some(native) = self.native else {
            return cx.defer_in(window, move |_, window, _| window.resize(natural));
        };
        let (x, y) = if first {
            self.saved_place().unwrap_or_else(|| overlay::middle(wanted))
        } else {
            native.rect().map_or((0, 0), |now| (now.x, now.y))
        };
        native.place(Rect { x, y, w: wanted.0, h: wanted.1 }, cx);
        if first {
            cx.defer_in(window, |bar, _, cx| bar.come_and_go(cx));
        }
    }
    fn saved_place(&self) -> Option<(i32, i32)> {
        let place = &self.data()["gui"]["barPosition"];
        let place = (place[0].as_f64()? as i32, place[1].as_f64()? as i32);
        overlay::is_reachable(place).then_some(place)
    }
    /// Goes back to the middle of the screen.
    pub fn center(&mut self, cx: &mut Context<Self>) {
        let Some(native) = self.native.filter(|_| self.drawn != (0, 0)) else { return };
        let (x, y) = overlay::middle(self.drawn);
        native.place(Rect { x, y, w: self.drawn.0, h: self.drawn.1 }, cx);
    }

    // The mouse.
    fn down(&mut self, target: Target, cx: &mut Context<Self>) {
        self.debug.down += 1;
        self.event(&format!("pointerdown {target:?}"), cx);
        tip::hover(None, cx);
        self.drag_from = (!target.is_tool() && !on(&self.data(), "gui.barLocked")).then(overlay::native::cursor);
        self.pressed = Some((target, Instant::now()));
        cx.stop_propagation();
        cx.notify();
    }
    fn moved(&mut self, held: bool, cx: &mut Context<Self>) {
        let Some(from) = self.drag_from.filter(|_| !self.dragging) else { return };
        if !held {
            self.drag_from = None;
            return;
        }
        let now = overlay::native::cursor();
        let far = ((now.0 - from.0) as f32).hypot((now.1 - from.1) as f32);
        // Less is just a click.
        if far < 5. {
            return;
        }
        let Some(native) = self.native else { return };
        self.dragging = true;
        self.pressed = None;
        native.start_drag();
        cx.notify();
        cx.spawn(async move |bar, cx| {
            overlay::dropped(native, cx).await;
            let _ = bar.update(cx, |bar, cx| {
                (bar.dragging, bar.drag_from) = (false, None);
                if let Some(place) = native.rect() {
                    let _ = bar.screen.keep_place("barPosition", json!([place.x, place.y]));
                }
                bar.event("dragged", cx);
                cx.notify();
            });
        })
        .detach();
    }
    fn up(&mut self, target: Target, cx: &mut Context<Self>) {
        self.debug.up += 1;
        self.event(&format!("pointerup {target:?}"), cx);
        cx.stop_propagation();
        cx.notify();
        self.drag_from = None;
        let pressed = self.pressed.take();
        if self.dragging {
            return;
        }
        // The press can get lost right after the bar came back, so a release alone is enough.
        let elsewhere = pressed.is_some_and(|(from, when)| when.elapsed() < Duration::from_secs(5) && from != target);
        let twice = self.last_act.as_ref().is_some_and(|(last, when)| *last == target && when.elapsed() < Duration::from_millis(300));
        if elsewhere || twice || target == Target::Nothing {
            return;
        }
        self.last_act = Some((target.clone(), Instant::now()));
        self.debug.acted += 1;
        self.screen.send(match target {
            Target::Preset(name) => Action::Apply(name, Source::Bar),
            Target::Empty | Target::Manager => Action::OpenManager,
            Target::Lock => Action::Set("gui.barLocked".into(), json!(!on(&self.data(), "gui.barLocked"))),
            Target::Close => Action::CloseBar,
            Target::Nothing => return,
        });
    }
    /// The mouse went over a button, or left it.
    fn over(&mut self, target: Target, text: SharedString, inside: bool, cx: &mut Context<Self>) {
        if inside {
            self.hovered = Some(target);
            tip::hover(Some(text), cx);
        } else if self.hovered.as_ref() == Some(&target) {
            self.hovered = None;
            tip::hover(None, cx);
        }
        cx.notify();
    }
    fn hover_bar(&mut self, inside: bool, cx: &mut Context<Self>) {
        self.inside = inside;
        self.event(if inside { "mouseenter" } else { "mouseleave" }, cx);
        self.fade();
        cx.notify();
    }

    // Finding out what is wrong.
    fn event(&mut self, text: &str, cx: &mut Context<Self>) {
        self.debug.last = text.split(' ').next().unwrap_or_default().to_owned();
        self.debug.last_at = Some(Instant::now());
        if !self.debug.on {
            return;
        }
        self.debug.queue.push_back(format!("{} {text}", chrono::Local::now().format("%H:%M:%S")));
        if self.debug.queue.len() > 50 {
            self.debug.queue.pop_front();
        }
        cx.notify();
    }
    fn tick(&mut self, cx: &mut Context<Self>) {
        if !self.debug.on {
            return;
        }
        self.debug.ticks += 1;
        if !self.debug.queue.is_empty() {
            let events: Vec<_> = self.debug.queue.drain(..).collect();
            self.screen.send(Action::BarLog(events.join(" ; ")));
        }
        cx.notify();
    }
    /// Answers `preset bartest`.
    pub fn test(&mut self, window: &Window) {
        let ago = |when: Option<Instant>| when.map_or("never".into(), |when| format!("{:.1}s ago", when.elapsed().as_secs_f32()));
        let (view, data, debug) = (self.screen.view(), self.data(), &self.debug);
        let place = self.native.and_then(Handle::rect).unwrap_or_default();
        let info = [
            format!("visible={} hidden={} hover={}", self.native.is_some_and(Handle::is_visible), self.hidden, self.inside),
            format!("state #{} received {}, busy={} inCombat={}", view.number, ago(debug.news_at), view.busy, view.in_combat),
            format!("buttons={} blocked={}", view.presets.iter().filter(|preset| preset.on_bar).count(), is_blocked(&view, &data)),
            format!("drag={} locked={}", self.dragging, on(&data, "gui.barLocked")),
            format!("events: down={} up={} click={} last={} {}", debug.down, debug.up, debug.acted, debug.last, ago(debug.last_at)),
            format!("window {}x{} at {},{} dpr={}", place.w, place.h, place.x, place.y, window.scale_factor()),
            format!("ticks={}", debug.ticks),
        ];
        self.screen.send(Action::BarSays(info.join(" | ")));
    }

    fn tool(&mut self, target: Target, shapes: &'static str, tip: &'static str, lit: bool, theme: &Theme, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let hovered = self.hovered.as_ref() == Some(&target);
        let danger = hovered && target == Target::Close;
        let ink = match (danger, lit, hovered) {
            (true, ..) => 0xffffff,
            (_, true, _) => theme.gold,
            (.., true) => theme.text,
            _ => theme.muted,
        };
        let back = if danger { see_through(0xb23a30, 1.) } else if hovered { see_through(theme.bg3, 1.) } else { see_through(theme.bg2, 0.92) };
        let text = SharedString::from(self.language().text(tip).to_owned());
        let (down, up, over) = (target.clone(), target.clone(), target.clone());
        div()
            .id(SharedString::from(format!("{target:?}")))
            .debug_selector(|| format!("bar {target:?}"))
            .w(u(22.))
            .h(u(20.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(u(5.))
            .bg(back)
            .cursor_pointer()
            .child(draw_glyph(shapes, ink, 12., &mut self.pictures, window, cx))
            .on_mouse_down(MouseButton::Left, cx.listener(move |bar, _, _, cx| bar.down(down.clone(), cx)))
            .on_mouse_up(MouseButton::Left, cx.listener(move |bar, _, _, cx| bar.up(up.clone(), cx)))
            .on_hover(cx.listener(move |bar, inside: &bool, _, cx| bar.over(over.clone(), text.clone(), *inside, cx)))
    }
    fn button(&mut self, preset: &Preset, view: &View, data: &Value, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let target = Target::Preset(preset.name.clone());
        let blocked = is_blocked(view, data);
        let state = State {
            hovered: self.hovered.as_ref() == Some(&target),
            pressed: self.pressed.as_ref().is_some_and(|(pressed, _)| *pressed == target),
            blocked,
            busy: view.busy,
            see_through: on(data, "gui.transparentBg"),
        };
        let language = self.language();
        let mut tip = vec![language.fill("Включить «{name}»", &[("name", &preset.name)])];
        if !preset.hotkey.is_empty() {
            tip.push(preset.hotkey.clone());
        }
        if view.in_combat && on(data, "blockInCombat") {
            tip.push(language.text("недоступно в бою").to_owned());
        }
        let tip = SharedString::from(tip.join(" · "));
        let (down, up, over) = (target.clone(), target.clone(), target);
        let name = preset.name.clone();
        bar_button(preset, data, state, &mut self.pictures, window, cx)
            .id(SharedString::from(format!("preset {name}")))
            .debug_selector(move || format!("bar {name}"))
            .map(|button| if blocked { button.cursor_not_allowed() } else { button.cursor_pointer() })
            .on_mouse_down(MouseButton::Left, cx.listener(move |bar, _, _, cx| bar.down(down.clone(), cx)))
            .on_mouse_up(MouseButton::Left, cx.listener(move |bar, _, _, cx| bar.up(up.clone(), cx)))
            .on_hover(cx.listener(move |bar, inside: &bool, _, cx| bar.over(over.clone(), tip.clone(), *inside, cx)))
    }
    fn empty(&self, view: &View, theme: &Theme, see_through_bar: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let text = self.language().text(if view.character.is_none() {
            "Зайдите в игру"
        } else if view.presets.is_empty() {
            "Нет пресетов"
        } else {
            "Все пресеты скрыты с панели"
        });
        let text = SharedString::from(text.to_owned());
        div()
            .id("empty")
            .debug_selector(|| "bar empty".into())
            .px(u(12.))
            .py(u(8.))
            .rounded(u(8.))
            .border_1()
            .border_dashed()
            .whitespace_nowrap()
            .cursor_pointer()
            .map(|empty| {
                if see_through_bar {
                    empty.border_color(see_through(0xffffff, 0.4)).text_color(rgb(0xffffff)).child(look::shaded(text))
                } else {
                    empty.border_color(rgb(theme.line)).text_color(rgb(theme.muted)).child(text)
                }
            })
            .on_mouse_down(MouseButton::Left, cx.listener(|bar, _, _, cx| bar.down(Target::Empty, cx)))
            .on_mouse_up(MouseButton::Left, cx.listener(|bar, _, _, cx| bar.up(Target::Empty, cx)))
    }
}
/// The bar shows it, but a click still goes to the mod, which knows best.
fn is_blocked(view: &View, data: &Value) -> bool {
    view.busy || view.in_combat && on(data, "blockInCombat")
}

impl Render for Bar {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (data, view) = (self.data(), self.screen.view());
        let theme = Theme::of(&data);
        window.set_rem_size(px(16. * look::zoom(&data)));
        self.pictures.next_frame(window, cx);
        if self.opacity.running() || self.tools.running() {
            window.request_animation_frame();
        }
        let clear = on(&data, "gui.transparentBg");
        let locked = on(&data, "gui.barLocked");
        let (lock, lock_tip) = if locked {
            (glyph::LOCKED, "Панель закреплена — нажмите, чтобы открепить")
        } else {
            (glyph::UNLOCKED, "Закрепить панель")
        };
        // Always there, so that the buttons don't jump, but only seen under the mouse.
        let tools = div()
            .flex()
            .justify_end()
            .gap(u(2.))
            .h(u(22.))
            .px(u(6.))
            .pt(u(2.))
            .opacity(self.tools.value())
            .child(self.tool(Target::Lock, lock, lock_tip, locked, &theme, window, cx))
            .child(self.tool(Target::Manager, glyph::GEAR, "Окно управления", false, &theme, window, cx))
            .child(self.tool(Target::Close, glyph::CLOSE, "Скрыть панель (вернуть: /8 preset bar)", false, &theme, window, cx));
        let mut buttons = look::row_of_buttons(&data).px(u(8.)).pt(u(2.)).pb(u(8.));
        let shown: Vec<_> = view.presets.iter().filter(|preset| preset.on_bar).collect();
        if shown.is_empty() {
            buttons = buttons.child(self.empty(&view, &theme, clear, cx));
        }
        for preset in shown {
            buttons = buttons.child(self.button(preset, &view, &data, window, cx));
        }
        let debug = self.debug.on.then(|| {
            let now = chrono::Local::now().format("%H:%M:%S");
            let Debug { down, up, acted, last, .. } = &self.debug;
            div().h(u(15.)).relative().overflow_hidden().bg(see_through(0, 0.75)).child(
                div()
                    .absolute()
                    .left(u(6.))
                    .top(u(1.))
                    .whitespace_nowrap()
                    .font_family("Consolas")
                    .text_size(u(10.))
                    .text_color(rgb(0x9fe870))
                    .child(format!("{now} #{} ↓{down} ↑{up} ✓{acted} {last}", view.number)),
            )
        });
        let whole = div()
            .id("bar")
            .flex()
            .flex_col()
            .font_family("Segoe UI")
            .text_size(u(13.))
            .line_height(relative(1.4))
            .text_color(rgb(theme.text))
            .opacity(self.opacity.value())
            .when(!clear, |bar| bar.bg(rgb(theme.bg)).rounded(px(8.)))
            .when(self.dragging, |bar| bar.cursor_grabbing())
            .child(tools)
            .child(buttons)
            .children(debug)
            .on_hover(cx.listener(|bar, inside: &bool, _, cx| bar.hover_bar(*inside, cx)))
            .on_mouse_down(MouseButton::Left, cx.listener(|bar, _, _, cx| bar.down(Target::Nothing, cx)))
            .on_mouse_up(MouseButton::Left, cx.listener(|bar, _, _, cx| bar.up(Target::Nothing, cx)))
            .on_mouse_move(cx.listener(|bar, event: &MouseMoveEvent, _, cx| bar.moved(event.pressed_button == Some(MouseButton::Left), cx)));
        let bar = cx.weak_entity();
        div().size_full().child(auto_size(whole, move |natural, window, cx| {
            let _ = bar.update(cx, |bar, cx| bar.fit(natural, window, cx));
        }))
    }
}
