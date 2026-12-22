//! The cooldown window (`CooldownWindow`, `FixedSkillContainers`, `NormalSkillContainer`).
use crate::{anim::Glide, frame::*, hub::{self, Hub}, native, parts::skill, theme::{self, Color}, ui::*};
use gpui::{prelude::*, *};
use std::{cell::{Cell, RefCell}, time::{Duration, Instant}};
use toolbox_tcc::{cooldowns::{self, Fixed}, Cooldown, CooldownBarMode, Tcc, WindowId};

pub struct View {
    /// The settings button, visible while the mouse is near.
    settings: Glide,
    left_at: Option<Instant>,
    drag: Option<Drag>,
    /// The skill that is or was dragged grows a little.
    grown: Option<(String, Glide)>,
}
/// A fixed skill on its way to another place.
struct Drag { from: (Fixed, usize), to: (Fixed, usize), icon: String, mouse: (i32, i32), moved: (f32, f32), /** Where the skills of its row make room. */ slots: Vec<Glide> }

/// Where a row of fixed skills is inside the window, for dropping something from the configuration window.
#[derive(Clone, Copy)]
struct Zone { bounds: Bounds<Pixels>, count: usize, side: f32, scale: f32 }
thread_local! {
    static ZONES: RefCell<[Option<Zone>; 2]> = const { RefCell::new([None; 2]) };
    static INCOMING: Cell<bool> = const { Cell::new(false) };
}
/// Something is being dragged towards this window: an empty second row makes room for it.
pub fn set_incoming(on: bool, cx: &mut App) { INCOMING.set(on); hub::redraw(cx, WindowId::Cooldowns); }
/// The row and place under a point of the screen.
pub fn place_at(x: i32, y: i32, cx: &App) -> Option<(Fixed, usize)> {
    let window = cx.global::<Hub>().windows.get(&WindowId::Cooldowns).filter(|w| w.native.is_visible())?.native.rect()?;
    ZONES.with_borrow(|zones| [Fixed::Main, Fixed::Secondary].into_iter().zip(zones).find_map(|(row, zone)| {
        let zone = (*zone)?;
        let mouse = point(px((x - window.x) as f32 / zone.scale), px((y - window.y) as f32 / zone.scale));
        zone.bounds.contains(&mouse).then(|| (row, (f32::from(mouse.x - zone.bounds.left()) / zone.side).round().clamp(0., zone.count as f32) as usize))
    }))
}

impl Widget for View {
    const TITLE: &'static str = "Cooldown bar";
    fn new(_: WindowId, _: &mut Context<Frame<Self>>) -> Self { Self { settings: Glide::at(0.), left_at: None, drag: None, grown: None } }
    fn render(&mut self, t: &mut Tcc, _: &mut Window, cx: &mut Context<Frame<Self>>) -> AnyElement {
        if self.left_at.is_some_and(|at| at.elapsed() >= Duration::from_secs(1)) { self.left_at = None; self.settings.go(0., 250); }
        if self.drag.is_none() && self.grown.as_ref().is_some_and(|(_, size)| !size.running()) { self.grown = None; }
        let content = match t.settings.cooldown_window_settings.mode { CooldownBarMode::Fixed => self.fixed(t, cx).into_any_element(), CooldownBarMode::Normal => normal(t).into_any_element() };
        div().p(u(5.)).child(content).into_any_element()
    }
    fn animating(&self, t: &Tcc) -> Option<u64> {
        let grown = self.grown.as_ref().is_some_and(|(_, size)| size.running());
        if self.drag.is_some() || grown || self.settings.running() { return Some(16); }
        skill::animating(t.cooldowns.all(), t).into_iter().chain(self.left_at.map(|_| 100)).min()
    }
    fn scene(t: &mut Tcc, name: &str) { scene(t, name); }
}
/// The skills without a place, the newest at the end.
fn loose(name: &'static str, list: &[Cooldown], part: f32, t: &Tcc) -> Stateful<Div> {
    let shape = t.settings.skill_shape.into();
    div().id(name).flex().children(list.iter().map(|c| {
        let icon = c.skill.icon.clone();
        skill::hideable(SharedString::from(icon.clone()), c, shape, skill::natural(shape) * part, t, move |t| cooldowns::hide_running(t, &icon)).tip(c.skill.short_name().to_owned())
    }))
}
fn normal(t: &Tcc) -> Div {
    // Nothing has a fixed place in this mode, so nothing can be dropped here.
    ZONES.set([None; 2]);
    let state = &t.cooldowns;
    div().col().items_start().child(loose("short", &state.short, 1., t)).child(loose("long", &state.long, 1., t))
        .child(loose("items", &state.items, 0.8, t).when(!t.settings.cooldown_window_settings.show_items, |s| s.invisible()))
}
impl View {
    fn fixed(&mut self, t: &Tcc, cx: &mut Context<Frame<Self>>) -> Stateful<Div> {
        let state = &t.cooldowns;
        let button = div().id("settings").absolute().left(u(-4.)).bottom(u(5.)).size(u(20.)).center().rounded(u(1.)).border(ua(1.)).border_color(theme::REVAMP_BORDER).bg(theme::REVAMP_BACKGROUND)
            .opacity(self.settings.value()).cursor_pointer().hover(|s| s.bg(theme::REVAMP_BACKGROUND.mix(theme::WHITE, 0.12)))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()).on_click(act(cooldowns::toggle_config)).tip("Configure skills")
            .child(icon("Settings", theme::WHITE).size(u(14.)));
        // Items come from the right: the first stays at the edge.
        let items = loose("items", &state.items, 0.85, t).flex_row_reverse().items_center().when(!t.settings.cooldown_window_settings.show_items, |s| s.invisible());
        let dot = (!state.secondary.is_empty() && !state.other.is_empty()).then(|| div().size(u(5.)).m(u(2.)).rounded_full().bg(theme::WHITE.a(0.13)));
        let shade = |inset: f32| div().cover().right(u(inset)).left(u(inset)).rounded(u(20.)).glow(theme::BLACK.a(0.3), 20.);
        let least = if INCOMING.get() && state.secondary.is_empty() { 59. } else { 0. };
        div().id("fixed").relative().mx(u(10.)).my(u(4.)).col()
            .on_hover(cx.listener(|this, inside: &bool, _, cx| {
                if *inside { this.widget.left_at = None; this.widget.settings.go(1., 250); } else { this.widget.left_at = Some(Instant::now()); }
                cx.notify();
            }))
            .child(div().relative().h(u(50.)).w_full().flex().justify_end().items_center().child(items).child(button))
            .child(div().relative().col().items_start()
                .child(shade(0.).bottom(u(62.)))
                .child(backdrop())
                .child(div().relative().mx(u(-2.)).mb(u(2.)).min_h(u(59.)).child(self.row(Fixed::Main, 59., t, cx)))
                .child(div().relative().mx(u(-2.)).mt(u(3.)).min_h(u(59.)).flex()
                    .child(div().relative().child(shade(0.)).child(self.row(Fixed::Secondary, least, t, cx)))
                    .child(div().h(u(59.)).center().children(dot))
                    .child(loose("other", &state.other, 1., t))))
    }
    /// One row of fixed skills, which can be dragged to another place.
    fn row(&self, row: Fixed, least: f32, t: &Tcc, cx: &mut Context<Frame<Self>>) -> Stateful<Div> {
        let (list, shape) = (t.cooldowns.row(row), t.settings.skill_shape.into());
        let (side, count) = (skill::natural(shape), list.len());
        let drag = self.drag.as_ref().filter(|drag| drag.from.0 == row);
        let skills = list.iter().enumerate().map(|(index, cooldown)| {
            let icon = cooldown.skill.icon.clone();
            let dragged = drag.filter(|drag| drag.from.1 == index);
            let (x, y) = match (dragged, drag) {
                (Some(drag), _) => (index as f32 * side + drag.moved.0, if drag.to.0 == row { 0. } else { drag.moved.1 }),
                (None, Some(drag)) => (drag.slots.get(index).map_or(index as f32 * side, |slot| slot.value()), 0.),
                _ => (index as f32 * side, 0.),
            };
            let size = side * self.grown.as_ref().filter(|(name, _)| *name == icon).map_or(1., |(_, size)| size.value());
            let handle = div().id("handle").absolute().top(u((size - 20.) / 2.)).left(u((size - 40.) / 2.)).w(u(40.)).h(u(20.)).cursor_ew_resize()
                .on_mouse_down(MouseButton::Left, cx.listener(move |this, _, window, cx| { cx.stop_propagation(); start_drag(this, (row, index), window, cx); }));
            let unfix = icon.clone();
            let shown = skill::removable(SharedString::from(icon), cooldown, shape, size, t, move |t| cooldowns::unfix(t, row, &unfix)).tip(cooldown.skill.short_name().to_owned())
                .absolute().left(u(x - (size - side) / 2.)).top(u(y - (size - side) / 2.)).child(handle);
            // What is dragged is drawn above its neighbours.
            if dragged.is_some() { deferred(shown).into_any_element() } else { shown.into_any_element() }
        });
        div().id(match row { Fixed::Main => "main", Fixed::Secondary => "secondary" }).relative().w(u((side * count as f32).max(least))).h(u(59.))
            .child(canvas(move |bounds, window, _| ZONES.with_borrow_mut(|zones| zones[row as usize] = Some(Zone { bounds, count, side: side * unit(window), scale: window.scale_factor() })), |_, _, _, _| {}).cover())
            .children(skills)
    }
}
/// Follow the mouse until the button is let go.
fn start_drag(this: &mut Frame<View>, from: (Fixed, usize), window: &mut Window, cx: &mut Context<Frame<View>>) {
    let (side, count, icon) = {
        let tcc = hub::shared(cx);
        let t = hub::lock(&tcc);
        let list = t.cooldowns.row(from.0);
        let Some(cooldown) = list.get(from.1) else { return };
        (skill::natural(t.settings.skill_shape.into()), list.len(), cooldown.skill.icon.clone())
    };
    let scale = window.scale_factor() * unit(window);
    let mut size = Glide::at(1.);
    size.go(1.12, 300);
    this.widget.grown = Some((icon.clone(), size));
    this.widget.drag = Some(Drag { from, to: from, icon, mouse: native::cursor(), moved: (0., 0.), slots: (0..count).map(|i| Glide::at(i as f32 * side)).collect() });
    cx.notify();
    cx.spawn(async move |this, cx| {
        while native::left_button_down() {
            cx.background_executor().timer(Duration::from_millis(16)).await;
            let (x, y) = native::cursor();
            let followed = this.update(cx, |this, cx| {
                // Only the other row is looked up; inside its own row a skill moves by its own middle.
                let other = place_at(x, y, cx).filter(|(row, _)| *row != from.0);
                let Some(drag) = &mut this.widget.drag else { return false };
                drag.moved = ((x - drag.mouse.0) as f32 / scale, (y - drag.mouse.1) as f32 / scale);
                let own = ((from.1 as f32 * side + drag.moved.0) / side).round().clamp(0., count.saturating_sub(1) as f32) as usize;
                drag.to = other.unwrap_or((from.0, own));
                for (index, slot) in drag.slots.iter_mut().enumerate() { slot.go(room(index, from.1, (other.is_none()).then_some(own)) * side, 200); }
                cx.notify();
                true
            });
            if !followed.unwrap_or(false) { return; }
        }
        let _ = this.update(cx, |this, cx| {
            let Some(drag) = this.widget.drag.take() else { return };
            if let Some((_, size)) = &mut this.widget.grown { size.go(1., 300); }
            hub::with(cx, |t| {
                // The rows may have changed meanwhile.
                let still = t.cooldowns.row(drag.from.0).get(drag.from.1).is_some_and(|c| c.skill.icon == drag.icon);
                if still && drag.to != drag.from { cooldowns::move_fixed(t, drag.from, drag.to); }
            });
            cx.notify();
        });
    }).detach();
}
/// Where the skill at `index` stands while the one of `from` hovers over `to` (`None`: over another row).
fn room(index: usize, from: usize, to: Option<usize>) -> f32 {
    let without = if index > from { index - 1 } else { index };
    (match to { Some(to) if without >= to => without + 1, _ => without }) as f32
}
/// The dark band behind the rows, which fades out to the left and right.
fn backdrop() -> Canvas<()> {
    crate::draw::shape(|bounds, window| {
        const DARK: Color = Color::rgb(0x222839);
        let unit = unit(window);
        let (left, width, top, half) = (f32::from(bounds.left()) - 4. * unit, f32::from(bounds.size.width) + 4. * unit, f32::from(bounds.top()), f32::from(bounds.size.height) / 2.);
        let mut strip = |x: f32, w: f32, visible: f32| {
            let mut band = |y: f32, h: f32, from: f32, to: f32| {
                let place = Bounds::new(point(px(x), px(y)), size(px(w), px(h)));
                window.paint_quad(fill(place, linear_gradient(180., linear_color_stop(DARK.a(from * visible), 0.), linear_color_stop(DARK.a(to * visible), 1.))));
            };
            let upper = half - 2. * unit;
            band(top + upper * 0.2, upper * 0.8, 0.01, 0.95);
            let (lower, height) = (top + half - 2. * unit, 45. * unit);
            band(lower, height * 0.8, 0.7, 0.07);
            band(lower + height * 0.8, height * 0.2, 0.07, 0.01);
            window.paint_quad(fill(Bounds::new(point(px(x), px(lower - unit)), size(px(w), px(unit))), theme::REVAMP_BORDER.a(visible)));
        };
        const STEPS: usize = 24;
        let step = width * 0.2 / STEPS as f32;
        for i in 0..STEPS {
            let visible = (i as f32 + 0.5) / STEPS as f32;
            strip(left + i as f32 * step, step, visible);
            strip(left + width - (i + 1) as f32 * step, step, visible);
        }
        strip(left + width * 0.2, width * 0.6, 1.);
    }).cover()
}

fn scene(t: &mut Tcc, name: &str) {
    use toolbox_tcc::{Class, ControlShape, CooldownMode, CooldownType, Skill};
    let now = t.now;
    let make = |id: u32, name: &str, icon: &str| Cooldown::new(Skill::new(id, Class::Warrior, name, "", icon), false);
    let on = |mut c: Cooldown, ms: u64, gone: i64, mode| { c.start_mode(ms, mode, now - gone); c };
    let names = ["bladestorm", "combo", "comboattack01", "crossway", "deadlywill", "jump", "poisonblowattack", "comboattack2", "shout"];
    let all: Vec<_> = names.iter().enumerate().map(|(i, n)| make(i as u32 * 100, n, &format!("icon_skills.{n}_tex"))).collect();
    let (one, normal) = (|i: usize| all[i % all.len()].clone(), CooldownMode::Normal);
    let state = &mut t.cooldowns;
    state.main = vec![one(0), on(one(1), 20_000, 6000, normal), one(2), on(one(3), 9000, 1700, normal), one(4), on(one(5), 240_000, 1000, normal)];
    state.secondary = vec![one(6), on(one(7), 8000, 2000, CooldownMode::Pre)];
    state.other = vec![on(one(8), 45_000, 30_000, normal), on(one(2), 5000, 4500, normal)];
    (state.short, state.long) = (state.other.clone(), vec![on(one(3), 90_000, 1000, normal), on(one(0), 400_000, 1000, normal)]);
    state.items = [("icon_items.applesmoothie_tex", 30), ("icon_items.add_extract_potion_1_tex", 120)].into_iter().enumerate()
        .map(|(i, (icon, seconds))| Cooldown::running(Skill::new(i as u32, Class::Common, "Item", "", icon), seconds, CooldownType::Item, normal, now - 3000)).collect();
    if name.contains("square") { t.settings.skill_shape = ControlShape::Square; }
    if name.contains("normal") { t.settings.cooldown_window_settings.mode = CooldownBarMode::Normal; }
    if name.contains("empty") { cooldowns::clear(t); }
}

#[cfg(test)]
mod tests {
    use super::room;
    #[test]
    fn skills_make_room_for_the_dragged_one() {
        let places = |from, to| (0..4).filter(|i| *i != from).map(|i| room(i, from, to)).collect::<Vec<_>>();
        assert_eq!(places(0, Some(0)), [1., 2., 3.]);
        assert_eq!(places(0, Some(2)), [0., 1., 3.]);
        assert_eq!(places(3, Some(1)), [0., 2., 3.]);
        assert_eq!(places(1, None), [0., 1., 2.]);
    }
}
