//! The pieces every TCC window is built from. Sizes are in TCC's own units through [`u`],
//! so a window's scale setting changes all of them together.
use crate::{anim::Glide, assets, hub, theme::{self, Color}};
use gpui::{prelude::*, *};
use std::rc::Rc;

mod rows;
pub use rows::*;
#[cfg(all(test, feature = "render"))]
mod tests;

/// The font of numbers and names (the original's Frutiger may not be shared, Segoe UI is its closest free look).
pub const FONT: &str = "Segoe UI";
/// Evenly spaced digits.
pub const MONO: &str = "Inconsolata";
pub const NOTO: &str = "Noto Sans Med";

/// A length in TCC's units: 1 is one pixel at a window scale of 1.
pub fn u(units: f32) -> Rems { rems(units / 16.) }
/// The same for text sizes and for places that want an absolute length.
pub fn ua(units: f32) -> AbsoluteLength { AbsoluteLength::Rems(u(units)) }
/// How many screen pixels one of TCC's units is in this window, for drawing with `canvas`.
pub fn unit(window: &Window) -> f32 { f32::from(window.rem_size()) / 16. }

/// One of TCC's own line icons, e.g. `svg("Close", theme::HP)`; give it a size with `.size(u(16.))`.
pub fn icon(name: &str, color: Color) -> Svg { svg().flex_none().path(SharedString::from(format!("tcc/svg/{name}.svg"))).text_color(color) }
/// One of TCC's own pictures, by its path under `resources/images`.
pub fn picture(path: &str) -> Img { img(SharedString::from(format!("tcc/images/{path}"))) }
/// A game icon such as `icon_skills.rapidfire_tex`, or an empty box while it isn't there.
pub fn game_icon(name: &str) -> Div {
    let holder = div().flex_none().overflow_hidden();
    match assets::icon_file(name) { Some(file) => holder.child(img(file).size_full()), None => holder }
}

pub trait StyledExt: Styled + Sized {
    fn row(self) -> Self { self.flex().flex_row().items_center() }
    fn col(self) -> Self { self.flex().flex_col() }
    /// In the middle, both ways.
    fn center(self) -> Self { self.flex().items_center().justify_center() }
    /// Cover the whole parent (which must be `.relative()`).
    fn cover(self) -> Self { self.absolute().top_0().left_0().right_0().bottom_0() }
    /// TCC's usual soft shadow.
    fn drop_shadow(self) -> Self { self.shadow(vec![shadow(0.4, 1.4, 4.)]) }
    fn glow(self, color: Color, blur: f32) -> Self {
        self.shadow(vec![BoxShadow { color: color.into(), offset: point(px(0.), px(0.)), blur_radius: px(blur), spread_radius: px(0.), inset: false }])
    }
}
impl<T: Styled> StyledExt for T {}
fn shadow(opacity: f32, offset: f32, blur: f32) -> BoxShadow {
    BoxShadow { color: theme::BLACK.a(opacity).into(), offset: point(px(offset), px(offset)), blur_radius: px(blur), spread_radius: px(0.), inset: false }
}

/// Text with a dark shadow behind it, readable on top of the game.
/// Text style (size, colour, weight, font) comes from the parent or from calls on the result.
pub fn shadowed(text: impl Into<SharedString>) -> Div {
    let text: SharedString = text.into();
    let shade = |x: f32, y: f32, opacity: f32| div().absolute().left(px(x)).top(px(y)).text_color(theme::BLACK.a(opacity)).whitespace_nowrap().child(text.clone());
    div().relative().whitespace_nowrap().child(shade(1., 1., 0.55)).child(shade(0., 1., 0.35)).child(shade(1., 0., 0.35)).child(text.clone())
}

// ---- small helpers for events
/// A click handler that works on the shared state. Use as `.on_click(act(|t| lfg::request_list(t)))`.
pub fn act(change: impl Fn(&mut toolbox_tcc::Tcc) + 'static) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
    move |_, _, cx| hub::with(cx, |t| change(t))
}
/// The same for a press (`on_mouse_down`), which also keeps the press from dragging the window.
pub fn press(change: impl Fn(&mut toolbox_tcc::Tcc) + 'static) -> impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static {
    move |_, _, cx| { cx.stop_propagation(); hub::with(cx, |t| change(t)); }
}

/// Text that appears next to the mouse, in a window of its own so that small windows don't cut it off.
pub trait Tip: StatefulInteractiveElement + Sized {
    fn tip(self, text: impl Into<SharedString>) -> Self {
        let text: SharedString = text.into();
        self.tip_with(move |_| div().child(text.clone()).into_any_element())
    }
    /// A tooltip with its own content. It is built when it opens; the state is locked meanwhile.
    fn tip_with(self, build: impl Fn(&mut toolbox_tcc::Tcc) -> AnyElement + 'static) -> Self {
        let build: Rc<dyn Fn(&mut toolbox_tcc::Tcc) -> AnyElement> = Rc::new(build);
        self.on_hover(move |inside, _, cx| crate::tooltip::hover(*inside, build.clone(), false, cx))
    }
    /// A tooltip that draws its own box and opens at once.
    fn tip_bare(self, build: impl Fn(&mut toolbox_tcc::Tcc) -> AnyElement + 'static) -> Self {
        let build: Rc<dyn Fn(&mut toolbox_tcc::Tcc) -> AnyElement> = Rc::new(build);
        self.on_hover(move |inside, _, cx| crate::tooltip::hover(*inside, build.clone(), true, cx))
    }
}
impl<T: StatefulInteractiveElement> Tip for T {}

// ---- small movements inside controls
/// A value on its way to `to`, remembered under `id`. For `RenderOnce` parts; a window's own movements use [`Glide`].
pub fn glide(id: impl Into<ElementId>, to: f32, ms: u64, window: &mut Window, cx: &mut App) -> f32 {
    let state = window.use_keyed_state(id, cx, |_, _| Glide::at(to));
    let glide = state.update(cx, |glide, _| { glide.go(to, ms); *glide });
    if glide.running() { window.request_animation_frame(); }
    glide.value()
}
/// Drawn by `draw(part)`, where the part glides to 1 while the thing is on (or the mouse is there) and back to 0.
#[derive(IntoElement)]
pub struct Fade { id: ElementId, on: Option<bool>, ms: u64, draw: Box<dyn FnOnce(f32) -> Div> }
pub fn fade(id: impl Into<ElementId>, on: bool, ms: u64, draw: impl FnOnce(f32) -> Div + 'static) -> Fade {
    Fade { id: id.into(), on: Some(on), ms, draw: Box::new(draw) }
}
pub fn hover_fade(id: impl Into<ElementId>, ms: u64, draw: impl FnOnce(f32) -> Div + 'static) -> Fade { Fade { id: id.into(), on: None, ms, draw: Box::new(draw) } }
impl RenderOnce for Fade {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let inside = self.on.is_none().then(|| window.use_keyed_state((self.id.clone(), "inside"), cx, |_, _| false));
        let on = inside.as_ref().map_or(self.on.unwrap_or(false), |inside| *inside.read(cx));
        let part = glide((self.id.clone(), "part"), on as u8 as f32, self.ms, window, cx);
        (self.draw)(part).id(self.id).when_some(inside, |s, inside| s.on_hover(move |on, _, cx| inside.update(cx, |inside, cx| { *inside = *on; cx.notify(); })))
    }
}
/// The soft light behind a settings row under the mouse (`GlowHoverGrid`). Put it first in a `.relative()` row.
pub fn row_glow(id: impl Into<ElementId>) -> Fade {
    const LIGHT: Color = Color::argb(0x11DDDDFF);
    hover_fade(id, 100, |part| {
        let (edge, middle) = (LIGHT.a(0.), LIGHT.a(part));
        div().cover().flex().child(div().h_full().w(relative(0.3)).bg(theme::gradient(90., edge, middle)))
            .child(div().h_full().w(relative(0.4)).bg(middle)).child(div().h_full().w(relative(0.3)).bg(theme::gradient(90., middle, edge)))
    })
}

// ---- controls
/// A picture-only button (`NostrumContentOpacityButtonStyle`): faint until the mouse is on it.
pub fn icon_button(id: impl Into<ElementId>, name: &str, size: f32, color: Color) -> Stateful<Div> {
    div().id(id).flex_none().center().size(u(size)).cursor_pointer().opacity(0.6).hover(|s| s.opacity(1.)).active(|s| s.opacity(0.4))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(icon(name, color).size(u(size * 0.7)))
}
/// A filled button (`NostrumMainButtonStyle`).
pub fn button(id: impl Into<ElementId>, text: impl Into<SharedString>, color: Color) -> Stateful<Div> {
    div().id(id).flex_none().center().px(u(12.)).h(u(28.)).rounded(u(4.)).bg(color).drop_shadow().cursor_pointer()
        .text_size(u(12.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::WHITE)
        .hover(move |s| s.bg(color.mix(theme::WHITE, 0.15))).active(move |s| s.bg(color.mix(theme::BLACK, 0.2)))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(text.into())
}
/// TCC's on/off switch (`MaterialSwitch`).
pub fn switch(id: impl Into<ElementId>, on: bool, toggle: impl Fn(bool, &mut Window, &mut App) + 'static) -> Stateful<Div> {
    div().id(id).flex_none().relative().w(u(40.)).h(u(20.)).cursor_pointer()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(fade("face", on, 150, |part| {
            let color = Color::rgb(0x808080).mix(theme::DEFENSIVE_STANCE, part);
            div().cover().child(div().absolute().top(u(3.)).left_0().w(u(40.)).h(u(14.)).rounded_full().bg(color.a(0.35)))
                .child(div().absolute().top_0().left(u(20. * part)).size(u(20.)).rounded_full().bg(color).drop_shadow())
        }))
        .on_click(move |_, window, cx| toggle(!on, window, cx))
}
/// A tick box (`NostrumMainCheckBoxStyle`).
pub fn check_box(id: impl Into<ElementId>, on: bool, size: f32, toggle: impl Fn(bool, &mut Window, &mut App) + 'static) -> Stateful<Div> {
    div().id(id).flex_none().center().size(u(size)).rounded(u(size * 0.2)).border_1().cursor_pointer()
        .border_color(if on { theme::MAIN } else { theme::WHITE.a(0.4) }).bg(if on { theme::MAIN.a(0.25) } else { theme::WHITE.a(0.03) })
        .hover(|s| s.border_color(theme::MAIN))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(fade("mark", on, 200, move |part| div().opacity(part).child(icon("Confirm", theme::MAIN).size(u(size * 0.7)))))
        .on_click(move |_, window, cx| toggle(!on, window, cx))
}

/// A slider (`NostrumDefaultSliderStyle`). `changed` gets the value while the mouse drags it.
pub fn slider(id: impl Into<ElementId>, value: f64, range: std::ops::RangeInclusive<f64>, step: f64, width: f32,
    changed: impl Fn(f64, &mut Window, &mut App) + 'static) -> Stateful<Div> {
    let (min, max) = (*range.start(), *range.end());
    let part = if max > min { ((value - min) / (max - min)).clamp(0., 1.) as f32 } else { 0. };
    let changed = Rc::new(changed);
    let place: Rc<std::cell::Cell<Option<Bounds<Pixels>>>> = Rc::default();
    let seek = {
        let place = place.clone();
        move |x: Pixels, window: &mut Window, cx: &mut App| {
            let Some(bounds) = place.get().filter(|b| b.size.width > px(0.)) else { return };
            let part = (f32::from(x - bounds.left()) / f32::from(bounds.size.width)).clamp(0., 1.) as f64;
            let raw = min + (max - min) * part;
            let value = if step > 0. { min + ((raw - min) / step).round() * step } else { raw };
            changed(value.clamp(min, max), window, cx);
        }
    };
    let (press, drag) = (seek.clone(), seek);
    let id: ElementId = id.into();
    let mark = Slide(id.clone());
    div().id(id.clone()).flex_none().relative().w(u(width)).h(u(16.)).cursor_pointer()
        .child(canvas(move |bounds, _, _| place.set(Some(bounds)), |_, _, _, _| {}).cover())
        .child(div().absolute().top(u(6.)).left_0().right_0().h(u(4.)).rounded(u(2.)).bg(theme::REVAMP_DARKER_BACKGROUND))
        .child(div().absolute().top(u(6.)).left_0().w(relative(part)).h(u(4.)).rounded(u(2.)).bg(theme::DEFENSIVE_STANCE.a(0.7)))
        .child(hover_fade("thumb", 200, move |light| {
            let color = theme::DEFENSIVE_STANCE.mix(theme::DEFENSIVE_STANCE_LIGHT, light);
            div().absolute().top(u(3.)).left(relative(part)).ml(u(-5.)).size(u(10.))
                .child(div().absolute().top(u(-5.)).left(u(-5.)).size(u(20.)).rounded_full().bg(color.a(0.3 * light)))
                .child(div().cover().rounded_full().bg(color).drop_shadow())
        }))
        .on_mouse_down(MouseButton::Left, move |event, window, cx| { cx.stop_propagation(); press(event.position.x, window, cx); })
        .on_drag(mark.clone(), |_, _, _, cx| cx.new(|_| Empty))
        .on_drag_move(move |event: &DragMoveEvent<Slide>, window, cx| if event.drag(cx).0 == id { drag(event.event.position.x, window, cx) })
}
#[derive(Clone)]
struct Slide(ElementId);

/// A scrolling column with TCC's thin scroll bar. Keep the `ScrollHandle` in the view.
pub fn scroll(id: impl Into<ElementId>, handle: &ScrollHandle, content: impl IntoElement) -> Div {
    let id = id.into();
    div().relative().flex().flex_col().min_h_0().overflow_hidden()
        .child(div().id(id.clone()).flex().flex_col().flex_1().min_h_0().overflow_y_scroll().track_scroll(handle).child(content))
        .child(scroll_bar((id, "bar"), handle.clone()))
}
/// What a [`scroll_bar`] can move. Everything in screen pixels.
pub trait Scrolls {
    /// How high the visible part is.
    fn view(&self) -> f32;
    /// How far it can be scrolled.
    fn more(&self) -> f32;
    fn at(&self) -> f32;
    fn go(&self, at: f32);
    /// The bar was taken, or let go.
    fn held(&self, _on: bool) {}
}
impl Scrolls for ScrollHandle {
    fn view(&self) -> f32 { self.bounds().size.height.into() }
    fn more(&self) -> f32 { self.max_offset().y.into() }
    fn at(&self) -> f32 { -f32::from(self.offset().y) }
    fn go(&self, at: f32) { self.set_offset(point(self.offset().x, px(-at))); }
}
impl Scrolls for ListState {
    fn view(&self) -> f32 { self.viewport_bounds().size.height.into() }
    fn more(&self) -> f32 { self.max_offset_for_scrollbar().y.into() }
    fn at(&self) -> f32 { -f32::from(self.scroll_px_offset_for_scrollbar().y) }
    fn go(&self, at: f32) { self.set_offset_from_scrollbar(point(px(0.), px(-at))); }
    fn held(&self, on: bool) { if on { self.scrollbar_drag_started() } else { self.scrollbar_drag_ended() } }
}
/// The thin bar at the right edge of a `.relative()` box; it only shows when there is more to see.
#[derive(IntoElement)]
pub struct ScrollBar { id: ElementId, of: Rc<dyn Scrolls> }
pub fn scroll_bar(id: impl Into<ElementId>, of: impl Scrolls + 'static) -> ScrollBar { ScrollBar { id: id.into(), of: Rc::new(of) } }
/// Length and place of the handle on a bar as long as the view.
fn thumb(view: f32, more: f32, at: f32) -> Option<(f32, f32)> {
    if more <= 1. || view <= 0. { return None; }
    let length = (view * view / (view + more)).max(24.).min(view);
    Some((length, (at / more).clamp(0., 1.) * (view - length)))
}
impl RenderOnce for ScrollBar {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        // Where on the handle the mouse holds it.
        let grip = window.use_keyed_state(self.id, cx, |_, _| None::<f32>);
        let of = self.of;
        canvas(|bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal), move |bounds, area, window, _| {
            let Some((length, top)) = thumb(of.view(), of.more(), of.at()) else { return };
            let middle = bounds.right() - px(4.5);
            window.paint_quad(fill(Bounds::new(point(middle, bounds.top()), size(px(1.), bounds.size.height)), theme::WHITE.a(0.2)));
            window.paint_quad(fill(Bounds::new(point(middle - px(2.), bounds.top() + px(top)), size(px(5.), px(length))), Color::rgb(0x777777)).corner_radii(px(2.5)));
            window.on_mouse_event({
                let (of, grip) = (of.clone(), grip.clone());
                move |event: &MouseDownEvent, phase, window, cx| {
                    if phase != DispatchPhase::Bubble || event.button != MouseButton::Left || !area.is_hovered(window) { return; }
                    cx.stop_propagation();
                    let y = f32::from(event.position.y - bounds.top()) - top;
                    if (0. ..=length).contains(&y) { of.held(true); grip.update(cx, |grip, _| *grip = Some(y)); }
                    else { of.go((of.at() + of.view().copysign(y)).clamp(0., of.more())); }
                    window.refresh();
                }
            });
            window.on_mouse_event({
                let (of, grip) = (of.clone(), grip.clone());
                move |event: &MouseMoveEvent, _, window, cx| {
                    let Some(held) = *grip.read(cx) else { return };
                    if event.pressed_button != Some(MouseButton::Left) { of.held(false); return grip.update(cx, |grip, _| *grip = None); }
                    let part = (f32::from(event.position.y - bounds.top()) - held) / (of.view() - length).max(1.);
                    of.go(part.clamp(0., 1.) * of.more());
                    window.refresh();
                }
            });
            window.on_mouse_event(move |_: &MouseUpEvent, _, _, cx| if grip.read(cx).is_some() { of.held(false); grip.update(cx, |grip, _| *grip = None); });
        }).absolute().top_0().bottom_0().right_0().w(px(9.))
    }
}

/// Pick one of several (`ComboBox`). The open list is kept per id by GPUI.
#[derive(IntoElement)]
pub struct Select {
    id: ElementId, choices: Vec<SharedString>, chosen: Option<usize>, width: Option<f32>, picked: Rc<dyn Fn(usize, &mut Window, &mut App)>,
    popup: Option<Entity<Popup>>,
}
/// Whether the list of a [`Select`] is open.
#[derive(Default)]
struct Popup { open: bool, closed_by: Option<Point<Pixels>> }
impl Popup {
    fn toggle(&mut self, click: &ClickEvent, cx: &mut Context<Self>) {
        // The press that closed the list may end in a click here too: that one must not open it again.
        let closed_it = matches!(click, ClickEvent::Mouse(click) if Some(click.down.position) == self.closed_by.take());
        self.open = !self.open && !closed_it;
        cx.notify();
    }
    fn close(&mut self, press: &MouseDownEvent, cx: &mut Context<Self>) { (self.open, self.closed_by) = (false, Some(press.position)); cx.notify(); }
}
/// `select("shape", ControlShape::ALL.iter().map(|s| s.label()), Some(0), |index, window, cx| ...)`
pub fn select(id: impl Into<ElementId>, choices: impl IntoIterator<Item = impl Into<SharedString>>, chosen: Option<usize>,
    picked: impl Fn(usize, &mut Window, &mut App) + 'static) -> Select {
    Select { id: id.into(), choices: choices.into_iter().map(Into::into).collect(), chosen, width: Some(130.), picked: Rc::new(picked), popup: None }
}
impl Select {
    pub fn width(mut self, width: f32) -> Self { self.width = Some(width); self }
    /// As wide as its text.
    pub fn fit(mut self) -> Self { self.width = None; self }
}
impl RenderOnce for Select {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let popup = self.popup.unwrap_or_else(|| window.use_keyed_state(self.id.clone(), cx, |_, _| Popup::default()));
        let is_open = popup.read(cx).open;
        let label = self.chosen.and_then(|i| self.choices.get(i).cloned()).unwrap_or_default();
        let (toggle, width) = (popup.clone(), self.width);
        div().id(self.id.clone()).group("select").relative().flex_none().when_some(width, |s, width| s.w(u(width)).px(u(8.))).h(u(26.)).row().gap(u(6.)).cursor_pointer()
            .rounded(u(3.)).text_size(u(12.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::WHITE.a(0.67)).when(width.is_some(), |s| s.hover(|s| s.bg(theme::WHITE.a(0.06))))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(move |click, _, cx| { cx.stop_propagation(); toggle.update(cx, |popup, cx| popup.toggle(click, cx)); })
            .child(div().flex_1().min_w_0().truncate().child(label))
            .child(icon("DownArrow", theme::WHITE.a(0.33)).size(u(8.)).group_hover("select", |s| s.text_color(theme::WHITE)))
            .when(is_open, |this| {
                let close = popup.clone();
                this.child(div().absolute().left_0().top(u(28.)).child(deferred(anchored().snap_to_window_with_margin(px(4.)).child(
                    div().id("list").occlude().min_w(u(width.unwrap_or(90.))).max_h(u(320.)).overflow_y_scroll().rounded(u(5.)).py(u(3.))
                        .bg(theme::REVAMP_BACKGROUND).border_1().border_color(theme::REVAMP_BORDER).drop_shadow()
                        .on_mouse_down_out(move |press, _, cx| close.update(cx, |popup, cx| popup.close(press, cx)))
                        .children(self.choices.iter().enumerate().map(|(index, choice)| {
                            let (picked, close, chosen) = (self.picked.clone(), popup.clone(), Some(index) == self.chosen);
                            div().id(index).px(u(8.)).py(u(4.)).cursor_pointer().whitespace_nowrap().when(chosen, |s| s.bg(theme::DEFENSIVE_STANCE.a(0.3)))
                                .hover(|s| s.bg(theme::WHITE.a(0.08))).child(choice.clone())
                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .on_click(move |_, window, cx| {
                                    cx.stop_propagation();
                                    close.update(cx, |popup, cx| { popup.open = false; cx.notify(); });
                                    picked(index, window, cx);
                                })
                        })),
                )).with_priority(10)))
            })
    }
}
/// Pick an enum value: `select_enum("shape", settings.skill_shape, ControlShape::ALL, ControlShape::label, |value, t| ...)`.
pub fn select_enum<T: Copy + PartialEq + 'static>(id: impl Into<ElementId>, value: T, all: &'static [T], label: fn(T) -> &'static str,
    picked: impl Fn(T, &mut toolbox_tcc::Tcc) + 'static) -> Select {
    select(id, all.iter().map(|v| label(*v)), all.iter().position(|v| *v == value), move |index, _, cx| hub::with(cx, |t| picked(all[index], t)))
}

/// A row of the settings: faint icon, name, and a control at the right end.
pub fn setting(icon_name: &str, name: impl Into<SharedString>, control: impl IntoElement) -> Div {
    let name: SharedString = name.into();
    div().relative().row().h(u(35.)).w_full().flex_none().child(row_glow(name.clone()))
        .child(div().w(u(32.)).flex_none().center().when(!icon_name.is_empty(), |s| s.child(icon(icon_name, theme::WHITE.a(0.3)).size(u(18.)))))
        .child(div().flex_1().min_w_0().mx(u(5.)).text_size(u(12.)).text_color(theme::WHITE.a(0.72)).child(name))
        .child(div().flex_none().mx(u(7.)).child(control))
}
