//! What every game overlay has in common (`TccWidget`): its place, the buttons next to it, dimming,
//! hiding, dragging and letting the mouse through.
use crate::{anim::Glide, autosize::auto_size, hub::{self, Command, Entry, Hub}, native::{self, Handle, Rect, Style}, theme, ui::*};
use gpui::{prelude::*, *};
use std::{cell::RefCell, rc::Rc, time::{Duration, Instant}};
use toolbox_tcc::{flight, visibility, ButtonsPosition, ClickThruMode, FlowDirection, Tcc, WindowId};

/// The small buttons that appear next to a window under the mouse (`WindowButtons`).
#[derive(Clone, Copy, Debug)]
pub struct Buttons { pub any: bool, pub hide: bool, pub auto_dim: bool, pub close: bool }
impl Buttons { pub const ALL: Self = Self { any: true, hide: true, auto_dim: true, close: true }; pub const NONE: Self = Self { any: false, ..Self::ALL }; }

/// The smallest size of a chat window, the only kind the player can resize.
const SMALLEST: (f64, f64) = (350., 84.);
/// What one overlay shows. Everything around it is done by [`Frame`].
pub trait Widget: Sized + 'static {
    /// The name next to the buttons.
    const TITLE: &'static str;
    const BUTTONS: Buttons = Buttons::ALL;
    /// Drag the window by its boundary and buttons.
    const MOVABLE: bool = true;
    /// The player can change its size; it is saved as `w` and `h`. Otherwise the content decides.
    const RESIZABLE: bool = false;
    /// The window has see-through gaps: only what is wrapped in [`solid`] takes the mouse.
    const GAPS: bool = false;
    fn new(id: WindowId, cx: &mut Context<Frame<Self>>) -> Self;
    /// Draw. The state is locked for the whole call: use `t`, never `hub::with`.
    /// Handlers run later, so they use `hub::with` (or `act`, `press`).
    fn render(&mut self, t: &mut Tcc, window: &mut Window, cx: &mut Context<Frame<Self>>) -> AnyElement;
    /// How often to draw while something moves, in ms; `None` while nothing does.
    /// The window is drawn anyway whenever its state changes.
    fn animating(&self, _t: &Tcc) -> Option<u64> { None }
    /// Extra reasons to be invisible (`true` = hide), e.g. an empty list.
    fn hidden(&self, _t: &Tcc) -> bool { false }
    /// Fill the state with a made-up scene (`name` picks one), for pictures.
    fn scene(_t: &mut Tcc, _name: &str) {}
}
type Solid = Rc<RefCell<Vec<Bounds<Pixels>>>>;
thread_local! { static SOLID: RefCell<Option<Solid>> = const { RefCell::new(None) }; }
/// Marks a part that takes the mouse, in windows with `GAPS`.
pub fn solid(part: impl IntoElement) -> Div {
    let list = SOLID.with(|solid| solid.borrow().clone());
    div().relative().child(part).children(list.map(|list| canvas(move |bounds, _, _| list.borrow_mut().push(bounds), |_, _, _, _| {}).cover()))
}

pub struct Frame<W: Widget> {
    pub widget: W,
    pub id: WindowId,
    native: Option<Handle>,
    opacity: Glide,
    buttons: Glide,
    boundary: Glide,
    mouse_inside: bool,
    left_at: Option<Instant>,
    dragging: bool,
    placed: bool,
    drawn: Rect,
    solid: Solid,
    /// A draw is already planned.
    planned: bool,
    boundaries_shown: bool,
}
pub(crate) fn open<W: Widget>(id: WindowId, cx: &mut App) -> anyhow::Result<Option<Entry>> {
    let fixture = hub::is_fixture(cx);
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::new(point(px(0.), px(0.)), size(px(64.), px(64.))))),
        titlebar: None, focus: false, show: false, kind: WindowKind::PopUp, is_resizable: false, is_minimizable: false,
        window_background: WindowBackgroundAppearance::Transparent, app_id: Some("tera.toolbox.tcc".into()), ..Default::default()
    };
    let solid = Solid::default();
    let parts = solid.clone();
    let window = cx.open_window(options, |window, cx| {
        window.set_window_title(&format!("TCC {}", W::TITLE));
        let native = native::handle(window).filter(|_| !fixture);
        if let Some(native) = native {
            native.no_system_frame();
            native.style(Style { topmost: true, no_focus: true, click_through: true });
        }
        cx.new(|cx| Frame {
            widget: W::new(id, cx), id, native, opacity: Glide::at(if fixture { 1. } else { 0. }), buttons: Glide::at(0.), boundary: Glide::at(0.),
            mouse_inside: false, left_at: None, dragging: false, placed: false, drawn: Rect::default(), solid, planned: false, boundaries_shown: false,
        })
    })?;
    let native = window.update(cx, |_, window, _| native::handle(window))?.unwrap_or(Handle(0));
    let scale = window.update(cx, |_, window, _| window.scale_factor())?;
    Ok(Some(Entry {
        handle: window.into(), native,
        command: Rc::new(move |command, cx| { let _ = window.update(cx, |frame, window, cx| frame.command(command, window, cx)); }),
        mouse: Some(Rc::new(move |x, y, t| {
            if t.visibility.show_boundaries { return true; }
            if !takes_mouse(t, id) { return false; }
            if !W::GAPS { return true; }
            let Some(rect) = native.rect() else { return false };
            let place = point(px((x - rect.x) as f32 / scale), px((y - rect.y) as f32 / scale));
            parts.borrow().iter().any(|part| part.contains(&place))
        })),
    }))
}
/// `OnClickThruModeChanged`.
fn takes_mouse(t: &Tcc, id: WindowId) -> bool {
    // While something is set up in the window, or the shortcut made the chat clickable, it always listens.
    match id {
        WindowId::Cooldowns if t.cooldowns.config_open => return true,
        WindowId::Chat(_) if t.interop.hotkeys.chat_clickable => return true,
        _ => {}
    }
    match t.window(id).map_or(ClickThruMode::Never, |w| w.click_thru_mode) {
        ClickThruMode::Never => true, ClickThruMode::Always => false, ClickThruMode::WhenDim => !visibility::dim(t),
        ClickThruMode::WhenUndim => visibility::dim(t), ClickThruMode::GameDriven => visibility::game_ui_on(t),
    }
}
/// How visible the window should be now (`OnVisibilityChanged`, `OnDimChanged`).
fn wanted_opacity(t: &Tcc, id: WindowId) -> f32 {
    let Some(w) = t.window(id) else { return 1. };
    if id == WindowId::Cooldowns && t.cooldowns.config_open { return w.max_opacity as f32; }
    if t.visibility.hide_all || !(visibility::visible(t) || w.show_always) { return 0.; }
    if !w.auto_dim || t.visibility.force_visible { return w.max_opacity as f32; }
    let flying = !w.undim_on_flying_guardian && flight::mission_in_progress(t);
    (if flying || visibility::dim(t) { w.dim_opacity } else { w.max_opacity }) as f32
}
impl<W: Widget> Frame<W> {
    fn command(&mut self, command: Command, window: &mut Window, cx: &mut Context<Self>) {
        match command {
            Command::Draw => { self.refresh(cx); cx.notify(); }
            Command::Show | Command::Hide => {}
            Command::Reload => self.place_again(window, cx),
            Command::Center => {
                let (screen, id) = (hub::screen(cx), self.id);
                let (w, h) = (self.drawn.w as f64, self.drawn.h as f64);
                hub::with(cx, move |t| t.edit_window(id, |base, class| {
                    let place = &mut base.place_mut(class).position;
                    (place.x, place.y) = ((1. - w / screen.w as f64) / 2., (1. - h / screen.h as f64) / 2.);
                }));
                self.place_again(window, cx);
            }
            Command::Close => { hub::forget(self.id, cx); window.remove_window(); }
        }
    }
    /// Bring opacity in line with the state; show or hide the real window.
    fn refresh(&mut self, cx: &mut Context<Self>) {
        let Some(native) = self.native else { return };
        let tcc = hub::shared(cx);
        let (wanted, boundaries) = {
            let t = hub::lock(&tcc);
            (if self.widget.hidden(&t) && !t.visibility.show_boundaries { 0. } else { wanted_opacity(&t, self.id) }, t.visibility.show_boundaries)
        };
        self.opacity.go(wanted, 100);
        if boundaries != self.boundaries_shown {
            self.boundaries_shown = boundaries;
            let (to, ms) = if boundaries { (1., 150) } else { (0., 1000) };
            self.boundary.go(to, ms);
            self.buttons.go(to, ms);
        }
        if wanted > 0. && self.placed && !native.is_visible() { native.show(true, false); native.raise(true); }
        if wanted == 0. && !self.opacity.running() && native.is_visible() { native.show(false, false); }
    }
    /// Draw again after `ms`, once.
    fn plan(&mut self, ms: u64, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.planned, true) { return; }
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(ms)).await;
            let _ = this.update(cx, |this, cx| { this.planned = false; this.refresh(cx); cx.notify(); });
        }).detach();
    }
    /// Go to the saved place now: a hidden window is not drawn, so it can't wait for that.
    fn place_again(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.placed { self.put(self.drawn.w, self.drawn.h, window, cx); }
        cx.notify();
    }
    /// Take the size of the content and stay on the screen (`CheckBounds`).
    fn fit(&mut self, natural: Size<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        if self.dragging { return; }
        let scale = window.scale_factor();
        let (w, h) = ((f32::from(natural.width) * scale).ceil() as i32, (f32::from(natural.height) * scale).ceil() as i32);
        if self.placed && (self.drawn.w, self.drawn.h) == (w, h) { return; }
        if self.native.is_none() {
            self.drawn = Rect { w, h, ..Rect::default() };
            self.placed = true;
            return cx.defer_in(window, move |_, window, _| window.resize(natural));
        }
        self.put(w, h, window, cx);
    }
    /// Move the window to its place on the game's screen.
    fn put(&mut self, w: i32, h: i32, window: &mut Window, cx: &mut Context<Self>) {
        let Some(native) = self.native else { return };
        let (screen, id) = (hub::screen(cx), self.id);
        let tcc = hub::shared(cx);
        let (place, off_screen) = {
            let t = hub::lock(&tcc);
            let Some(base) = t.window(id) else { return };
            (base.place(t.my_class()).position, base.allow_off_screen)
        };
        let mut rect = Rect { x: screen.x + (place.x * screen.w as f64).round() as i32, y: screen.y + (place.y * screen.h as f64).round() as i32, w, h };
        if !off_screen {
            // 1 is the far edge of the game's screen, where some windows start, and not the next screen's near edge.
            if place.x == 1. { rect.x -= w; }
            if place.y == 1. { rect.y -= h; }
            rect = keep_on_screen(rect);
        }
        self.drawn = rect;
        native.place(rect, cx);
        if !std::mem::replace(&mut self.placed, true) { cx.defer_in(window, |this, _, cx| this.refresh(cx)); }
    }
    pub fn start_drag(&mut self, cx: &mut Context<Self>) {
        let Some(native) = self.native.filter(|_| W::MOVABLE) else { return };
        self.dragging = true;
        self.boundary.go(1., 150);
        native.start_drag();
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(80)).await;
            while native.is_moving() || native::left_button_down() { cx.background_executor().timer(Duration::from_millis(40)).await; }
            let _ = this.update(cx, |this, cx| this.dropped(cx));
        }).detach();
    }
    /// The window was let go: remember where, and put the buttons on the side with more room.
    fn dropped(&mut self, cx: &mut Context<Self>) {
        self.dragging = false;
        if !self.boundaries_shown { self.boundary.go(0., 1000); }
        let (Some(rect), screen, id) = (self.native.and_then(Handle::rect), hub::screen(cx), self.id) else { return };
        let middle = rect.y + rect.h / 2 - screen.y;
        hub::with(cx, |t| {
            let off_screen = t.window(id).is_some_and(|w| w.allow_off_screen);
            let rect = if off_screen { rect } else { keep_on_screen(rect) };
            t.edit_window(id, |base, class| {
                let place = base.place_mut(class);
                (place.position.x, place.position.y) = ((rect.x - screen.x) as f64 / screen.w as f64, (rect.y - screen.y) as f64 / screen.h as f64);
                if (screen.h / 2 - middle).abs() > screen.h / 15 {
                    place.buttons = if middle >= screen.h / 2 { ButtonsPosition::Above } else { ButtonsPosition::Below };
                    base.buttons_position = base.place(class).buttons;
                }
            });
        });
        self.placed = false;
        cx.notify();
    }
    /// Change the size with the mouse until the button is let go.
    fn start_resize(&mut self, horizontal: bool, vertical: bool, window: &mut Window, cx: &mut Context<Self>) {
        let (start, scale, id) = (native::cursor(), window.scale_factor() as f64 * unit(window) as f64, self.id);
        let tcc = hub::shared(cx);
        let from = hub::lock(&tcc).window(id).map_or((0., 0.), |w| (w.w, w.h));
        cx.spawn(async move |this, cx| while native::left_button_down() {
            cx.background_executor().timer(Duration::from_millis(16)).await;
            let now = native::cursor();
            if this.update(cx, |_, cx| {
                hub::with(cx, |t| t.edit_window(id, |w, _| {
                    if horizontal { w.w = (from.0 + (now.0 - start.0) as f64 / scale).max(SMALLEST.0); }
                    if vertical { w.h = (from.1 + (now.1 - start.1) as f64 / scale).max(SMALLEST.1); }
                }));
                cx.notify();
            }).is_err() { break; }
        }).detach();
    }
    fn hovered(&mut self, inside: bool, cx: &mut Context<Self>) {
        // Until the mouse first moves over a window, GPUI takes the corner for its place.
        let (x, y) = native::cursor();
        let inside = inside && self.native.and_then(Handle::rect).is_none_or(|rect| rect.contains(x, y));
        if !inside && !self.mouse_inside { return; }
        self.mouse_inside = inside;
        let tcc = hub::shared(cx);
        let hidden = hub::lock(&tcc).settings.hide_handles;
        if inside { if !hidden { self.buttons.go(1., 150); } } else { self.left_at = Some(Instant::now()); }
        cx.notify();
    }
    fn button_row(&self, t: &Tcc, cx: &mut Context<Self>) -> Div {
        let (id, base) = (self.id, t.window(self.id).cloned().unwrap_or_default());
        let edit = move |change: fn(&mut toolbox_tcc::settings::WindowBase, toolbox_tcc::Class)| act(move |t| { t.edit_window(id, change); t.edit_settings(|_| {}); });
        // These stay the same size at any window scale, so they are always easy to hit.
        let small = |id: &'static str, name: &str, color| div().id(id).center().w(px(20.)).h(px(20.)).mx(px(5.)).my(px(2.)).cursor_pointer()
            .opacity(0.7).hover(|s| s.opacity(1.)).on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()).child(icon(name, color).size(px(14.)));
        div().flex().child(div().row().m(px(3.)).bg(theme::Color::argb(0xDD222233)).border_1().border_color(theme::Color::argb(0x88555555)).text_size(px(14.)).font_family(FONT)
            .child(div().ml(px(10.)).mr(px(5.)).whitespace_nowrap().text_color(theme::WHITE.a(0.33)).child(W::TITLE))
            .when(W::BUTTONS.hide, |row| row.child(small("hide", "Hide", theme::WHITE).tip("Hide").on_click(edit(|w, _| w.visible = false))))
            .child(small("pin", if base.show_always { "Pin" } else { "Unpin" }, theme::WHITE).tip("Show always").on_click(edit(|w, _| w.show_always = !w.show_always)))
            .when(W::BUTTONS.auto_dim, |row| row.child(small("dim", if base.auto_dim { "BlurOn" } else { "BlurOff" }, theme::WHITE).tip("Auto dim").on_click(edit(|w, _| w.auto_dim = !w.auto_dim))))
            .child(small("global", "CheckAll", theme::WHITE).tip("Apply current position to all classes").on_click(edit(|w, class| w.make_global(class))))
            .when(W::BUTTONS.close, |row| row.child(small("close", "Close", theme::HP).tip("Close").on_click(edit(|w, _| w.enabled = false)))))
            .when(W::MOVABLE, |row| row.cursor_move().on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| this.start_drag(cx))))
    }
}
/// Move a window that sticks out of the screens back in.
fn keep_on_screen(rect: Rect) -> Rect {
    let corners = [(rect.x, rect.y), (rect.x + rect.w - 1, rect.y), (rect.x, rect.y + rect.h - 1), (rect.x + rect.w - 1, rect.y + rect.h - 1)];
    if corners.iter().all(|(x, y)| native::on_screen(*x, *y)) { return rect; }
    let screen = native::screen_at(rect.x + rect.w / 2, rect.y + rect.h / 2);
    Rect { x: rect.x.min(screen.x + screen.w - rect.w).max(screen.x), y: rect.y.min(screen.y + screen.h - rect.h).max(screen.y), ..rect }
}
impl<W: Widget> Render for Frame<W> {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let fixture = self.native.is_none();
        if self.left_at.is_some_and(|at| at.elapsed() >= Duration::from_secs(2)) {
            self.left_at = None;
            if !self.mouse_inside && !self.boundaries_shown { self.buttons.go(0., 1000); }
        }
        let tcc = hub::shared(cx);
        let mut t = hub::lock(&tcc);
        if !fixture { t.now = t.now.max(hub::clock()); }
        let base = t.window(self.id).cloned().unwrap_or_default();
        window.set_rem_size(px(16. * if base.scale > 0. { base.scale as f32 } else { 1. }));
        self.solid.borrow_mut().clear();
        SOLID.set(Some(self.solid.clone()));
        let content = self.widget.render(&mut t, window, cx);
        let above = base.place(t.my_class()).buttons == ButtonsPosition::Above;
        let shown = if fixture { 0. } else { self.buttons.value() };
        let buttons = W::BUTTONS.any.then(|| self.button_row(&t, cx).opacity(shown)).map(|row| if W::GAPS && shown > 0. { solid(row).into_any_element() } else { row.into_any_element() });
        SOLID.set(None);
        let at_end = self.id == WindowId::Buffs && t.settings.buff_window_settings.direction == FlowDirection::RightToLeft;
        let animating = self.widget.animating(&t);
        drop(t);
        if !fixture {
            let moving = self.opacity.running() || self.buttons.running() || self.boundary.running();
            let next = if moving { Some(16) } else { animating.or(self.left_at.map(|_| 200)) };
            // Faded out but still there: one more look, or an invisible window would keep taking clicks.
            let leaving = !moving && self.opacity.value() == 0. && self.native.is_some_and(Handle::is_visible);
            if leaving { self.plan(16, cx); }
            if let Some(ms) = next.filter(|_| self.opacity.value() > 0. || moving || !self.placed) { self.plan(ms, cx); }
        }
        let boundary = self.boundary.value();
        let (above_row, below_row) = if above { (buttons, None) } else { (None, buttons) };
        let body = div().relative()
            .when(W::RESIZABLE, |s| s.w(u(base.w.max(SMALLEST.0) as f32)).h(u(base.h.max(SMALLEST.1) as f32)))
            .child(content)
            .when(boundary > 0.01, |s| s.child(div().cover().opacity(boundary).rounded(u(5.)).border_2().border_color(theme::WHITE.a(0.27)).bg(theme::WHITE.a(0.02))
                .when(self.boundaries_shown && W::MOVABLE, |s| s.occlude().cursor_move().on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| this.start_drag(cx))))))
            .when(W::RESIZABLE && !fixture, |s| s
                .child(div().absolute().top_0().bottom_0().right_0().w(px(5.)).cursor_ew_resize().on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| { cx.stop_propagation(); this.start_resize(true, false, window, cx) })))
                .child(div().absolute().left_0().right_0().bottom_0().h(px(5.)).cursor_ns_resize().on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| { cx.stop_propagation(); this.start_resize(false, true, window, cx) })))
                .child(div().absolute().right_0().bottom_0().size(px(10.)).cursor_nwse_resize().on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| { cx.stop_propagation(); this.start_resize(true, true, window, cx) }))));
        let whole = div().id("frame").col().map(|s| if at_end { s.items_end() } else { s.items_start() }).font_family(FONT).text_color(theme::WHITE)
            .opacity(if self.dragging { 0.7 } else { 1. }).children(above_row).child(div().opacity(self.opacity.value()).child(body)).children(below_row)
            .on_hover(cx.listener(|this, inside: &bool, _, cx| this.hovered(*inside, cx)))
            .when(W::MOVABLE && !W::BUTTONS.any, |s| s.on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| this.start_drag(cx))));
        let view = cx.weak_entity();
        // A picture gets a game-like colour behind it, to judge see-through parts.
        div().size_full().when(fixture, |s| s.bg(theme::Color::rgb(0x3A4650))).child(auto_size(whole, move |natural, window, cx| {
            let _ = view.update(cx, |this, cx| this.fit(natural, window, cx));
        }))
    }
}
/// Keep other windows from being raised above this one while `open`.
pub fn keep_order(cx: &mut App, open: bool) {
    let count = &mut cx.global_mut::<Hub>().keep_order;
    *count = if open { *count + 1 } else { count.saturating_sub(1) };
}
