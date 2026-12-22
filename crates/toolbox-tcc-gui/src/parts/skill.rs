//! Skill icons with their cooldowns (`UI/Controls/Skills`).
//!
//! `size` is the side of the whole control in TCC's units: a round one is 55 in the original, a square
//! one 54 and a rhomb 65 (`NATURAL`); all its parts grow with it. One-time effects (the flash when a
//! skill is ready, a reset, the blinking) move by themselves; for the dark slice and the time,
//! a window has to draw again as often as [`animating`] says.
use crate::{assets, draw::*, theme::{self, Color}, ui::*};
use gpui::{prelude::*, *};
use std::{cell::RefCell, collections::HashSet, f32::consts::PI, time::{Duration, Instant}};
use toolbox_tcc::{Cooldown, CooldownDecimalMode, CooldownMode, SkillWithEffect, Tcc};

/// The size of the original control in this shape.
pub const fn natural(shape: Outline) -> f32 { match shape { Outline::Round => 55., Outline::Square => 54., Outline::Rhomb => 65. } }
const EFFECT: Color = Color::rgb(0xFFBD3D);
const EFFECT_GLOW: Color = Color::rgb(0xFFFFAA);

/// A skill that is cooling down, as in the cooldown window: icon, dark slice and time left (`SkillControl`).
pub fn running(id: impl Into<ElementId>, cooldown: &Cooldown, shape: Outline, size: f32, t: &Tcc) -> Stateful<Div> { control(id, cooldown, shape, size, t, false) }
/// A skill with a fixed place, as in the class windows: always there, darker while it cools down,
/// glowing when `flash_on_available` and ready. `shape` is `t.settings.skill_shape.into()` unless a layout fixes it (`FixedSkillControl`).
pub fn fixed(id: impl Into<ElementId>, cooldown: &Cooldown, shape: Outline, size: f32, t: &Tcc) -> Stateful<Div> { control(id, cooldown, shape, size, t, true) }
/// A fixed skill with a ring around it for the effect it leaves (`RoundSkillEffectControl`, `RhombSkillEffectControl`).
/// `size` is that of the skill inside; the ring sticks out of the element, as if by a negative margin.
pub fn with_effect(id: impl Into<ElementId>, skill: &SkillWithEffect, shape: Outline, size: f32, t: &Tcc) -> Stateful<Div> {
    let (k, left, effect) = (size / natural(shape), skill.effect.factor(t.now) as f32, &skill.effect);
    let time = toolbox_tcc::text::format_seconds((effect.seconds(t.now) + 0.5) as u64);
    let on = !effect.is_available(t.now);
    // Everything around the skill is placed from its middle.
    let around = |side: f32| div().absolute().left(u((size - side * k) / 2.)).top(u((size - side * k) / 2.)).size(u(side * k));
    let whole = div().id(id).relative().flex_none().size(u(size));
    if shape != Outline::Rhomb {
        return whole.child(around(58.).child(arc(0., 360. * left, 7. * k, EFFECT).size_full()))
            .child(around(0.95 * natural(shape)).child(fixed("skill", &skill.cooldown, shape, size * 0.95, t)))
            .when(on, |s| s.child(around(58.).child(div().absolute().top(u(-4. * k)).right(u(2. * k)).min_w(u(20. * k)).px(u(4. * k)).center().rounded(u(5. * k)).bg(EFFECT)
                .opacity(0.85).drop_shadow().font_family(MONO).text_size(u(15. * k)).line_height(u(18. * k)).text_color(Color::argb(0xDD000000)).child(time))));
    }
    whole.child(around(65.).child(fixed("skill", &skill.cooldown, shape, size, t)))
        .when(on, |s| s.child(around(49. * SQRT2).child(rhomb_box(EFFECT.a(0.31), theme::TRANSPARENT, 0.).size_full())))
        .child(around(71.).child(rhomb_arc(32., 32. + 296. * left, 3. * k).size_full()))
        .when(on, |s| s.child(around(71.).child(div().absolute().top(u(-1. * k)).left(u(23.5 * k)).size(u(24. * k)).center()
            .child(rhomb_glow(24. * SQRT2 * k, EFFECT_GLOW.a(0.35)))
            .child(centered(24., 24. * SQRT2, k).child(rhomb_box(EFFECT, theme::TRANSPARENT, 0.).size_full()))
            .child(div().relative().mt(u(-2. * k)).font_weight(FontWeight::SEMIBOLD).text_size(u(15. * k)).text_color(Color::argb(0xDD222222)).child(time)))))
}
/// A skill of the cooldown window that isn't fixed: a button to hide it appears when the mouse is at its top.
pub fn hideable(id: impl Into<ElementId>, cooldown: &Cooldown, shape: Outline, size: f32, t: &Tcc, hide: impl Fn(&mut Tcc) + 'static) -> Stateful<Div> {
    let k = size / natural(shape);
    running(id, cooldown, shape, size, t).child(CornerButton { k, name: "Hide", inset: 3., color: Color::rgb(0xFF8C00), tip: "Hide", clicked: std::rc::Rc::new(hide) })
}
/// A fixed skill of the cooldown window: a button to take it out appears when the mouse is at its top.
pub fn removable(id: impl Into<ElementId>, cooldown: &Cooldown, shape: Outline, size: f32, t: &Tcc, remove: impl Fn(&mut Tcc) + 'static) -> Stateful<Div> {
    let k = size / natural(shape);
    fixed(id, cooldown, shape, size, t).child(CornerButton { k, name: "Close", inset: 5., color: theme::HP, tip: "Remove", clicked: std::rc::Rc::new(remove) })
}
/// How often a window with these cooldowns has to be drawn, for `Widget::animating`.
pub fn animating<'a>(cooldowns: impl IntoIterator<Item = &'a Cooldown>, t: &Tcc) -> Option<u64> {
    let every = |cooldown: &Cooldown| match cooldown.seconds(t.now) {
        left if left <= 0. => None,
        // Like the original, a long cooldown moves once a second; its time must still change on time.
        left if cooldown.duration > 30_000 => Some(if left < 10. && t.settings.cooldowns_decimal_mode != CooldownDecimalMode::Never { 100 } else { 250 }),
        _ => Some(50),
    };
    cooldowns.into_iter().filter_map(every).min()
}
/// A game icon in this shape, as skills and lists show it.
pub fn icon_in(name: &str, shape: Outline, side: f32) -> Div {
    if shape == Outline::Rhomb { return div().flex_none().size(u(side)).children(assets::icon_file(name).map(|file| rhomb_picture(file).size_full())); }
    let round = |picture: Img| if shape == Outline::Round { picture.rounded_full() } else { picture };
    div().flex_none().size(u(side)).children(assets::icon_file(name).map(|file| round(img(file).size_full())))
}

/// A picture cut to a rhomb, one row of screen pixels at a time: GPUI only cuts to boxes.
fn rhomb_picture(file: std::path::PathBuf) -> Canvas<Option<std::sync::Arc<RenderImage>>> {
    canvas(move |_, window, cx| window.use_asset::<ImgResourceLoader>(&Resource::Path(file.into()), cx).and_then(Result::ok), |bounds, image, window, _| {
        let Some(image) = image else { return };
        let row = 1. / window.scale_factor();
        let (center, half, height) = (bounds.center(), f32::from(bounds.size.width) / 2., f32::from(bounds.size.height));
        for i in 0..(height / row) as usize {
            let top = i as f32 * row;
            let reach = px(half * (1. - ((top + row / 2.) / height * 2. - 1.).abs()));
            let mask = Bounds::from_corners(point(center.x - reach, bounds.top() + px(top)), point(center.x + reach, bounds.top() + px(top + row)));
            window.with_content_mask(Some(ContentMask { bounds: mask }), |window| { let _ = window.paint_image(bounds, bounds, Corners::default(), image.clone(), 0, false); });
        }
    })
}

const SQRT2: f32 = std::f32::consts::SQRT_2;
fn control(id: impl Into<ElementId>, cooldown: &Cooldown, shape: Outline, size: f32, t: &Tcc, fixed: bool) -> Stateful<Div> {
    let running = !cooldown.is_available(t.now);
    div().id(id).relative().flex_none().size(u(size)).child(Body {
        shape, fixed, running, k: size / natural(shape), icon: cooldown.skill.icon.clone().into(),
        slice: cooldown.slice(t.now) as f32, pre: cooldown.mode == CooldownMode::Pre,
        time: cooldown.label(t.now, t.settings.cooldowns_decimal_mode).into(), resets: cooldown.resets, stops: cooldown.stops,
        // Only a ready skill blinks, and only in a fight.
        warning: fixed && !running && cooldown.flash_on_available && t.settings.class_window_settings.flash_available_skills && (t.game.combat() || t.game.encounter),
    })
}
/// A box of `side` in the middle of one of `of` units.
fn centered(of: f32, side: f32, k: f32) -> Div { div().absolute().left(u((of - side) / 2. * k)).top(u((of - side) / 2. * k)).size(u(side * k)) }

/// What a skill has shown already, to play each effect once.
struct Seen { resets: u32, stops: u32, running: bool, ready: Option<Instant>, reset: Option<Instant>, warning: Option<Instant> }
#[derive(IntoElement)]
struct Body { shape: Outline, fixed: bool, running: bool, k: f32, icon: SharedString, slice: f32, pre: bool, time: SharedString, resets: u32, stops: u32, warning: bool }
impl RenderOnce for Body {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (k, shape, whole) = (self.k, self.shape, natural(self.shape));
        let seen = window.use_keyed_state("seen", cx, |_, _| Seen { resets: self.resets, stops: self.stops, running: self.running, ready: None, reset: None, warning: None });
        // How far each effect is: the flash (0.2 s), the reset (0.5 s) and how long the skill has been blinking, in seconds.
        let (ready, reset, warning) = seen.update(cx, |seen, _| {
            let now = Instant::now();
            if self.fixed && ((seen.running && !self.running) || seen.stops != self.stops || (self.warning && seen.warning.is_none())) { seen.ready = Some(now); }
            if self.fixed && seen.resets != self.resets { seen.reset = Some(now); }
            seen.warning = if self.warning { seen.warning.or(Some(now)) } else { None };
            (seen.resets, seen.stops, seen.running) = (self.resets, self.stops, self.running);
            let part = |start: &mut Option<Instant>, length: f32| {
                let part = start.map(|at| now.duration_since(at).as_secs_f32() / length).filter(|part| *part < 1.);
                if part.is_none() { *start = None; }
                part
            };
            (part(&mut seen.ready, 0.2), part(&mut seen.reset, 0.5), seen.warning.map(|at| now.duration_since(at).as_secs_f32()))
        });
        if ready.is_some() || reset.is_some() { wake(16, window, cx); } else if warning.is_some() { wake(40, window, cx); }

        let color = if self.pre { theme::PRE_COOLDOWN_ARC } else { theme::COOLDOWN_ARC };
        let slice = |side: f32| centered(whole, side, k).child(pie(0., 359.9 * self.slice, shape, color).size_full());
        let flash = ready.map(|part| 1. - part);
        // The ring of a reset: 30 units thick at first, thinner and thinner.
        let ring = reset.map(|part| 30. * (1. - part) * (1. - part));
        let ring = |side: f32| ring.map(|thick| centered(whole, side, k).child(shape_ring(shape == Outline::Square, thick * k).size_full()));
        let label = self.time.clone();
        let label = move || div().relative().text_size(u(15. * k)).line_height(u(18. * k)).text_color(Color::argb(0xDDFFFFFF)).whitespace_nowrap().child(label);
        let shade = |s: Div| if self.fixed { s.shadow(vec![BoxShadow { color: theme::BLACK.a(0.3).into(), offset: point(px(0.7), px(0.7)), blur_radius: px(3.), spread_radius: px(0.), inset: false }]) } else { s };
        let timed = !self.fixed || self.running;
        let body = div().relative().size(u(whole * k));
        match shape {
            Outline::Round => {
                let edge = || centered(whole, 51., k).rounded_full().border(ua(k)).border_color(theme::SKILL_STROKE);
                body.child(centered(whole, 51., k).child(picture("slot_bg_neutral.png").size_full().rounded_full()))
                    .child(centered(whole, 51., k).child(icon_in(&self.icon, shape, 51. * k))).child(edge()).child(slice(51.))
                    .children(flash.map(|on| div().cover().rounded_full().border(ua(2. * k)).border_color(theme::WHITE.a(on)).bg(theme::WHITE.a(0.4 * on))))
                    .when(timed, |s| s.child(shade(div().absolute().right_0().bottom_0().min_w(u(12. * k)).px(u(4. * k)).center().rounded(u(5. * k))
                        .bg(theme::REVAMP_BACKGROUND).border(ua(k)).border_color(theme::REVAMP_BORDER)).child(label())))
                    .children(ring(51.))
            }
            Outline::Square => {
                body.child(centered(whole, 48., k).child(picture("slot_bg_neutral.png").size_full())).child(centered(whole, 48., k).child(icon_in(&self.icon, shape, 48. * k)))
                    .child(centered(whole, 48., k).border(ua(k)).border_color(theme::SKILL_STROKE))
                    .children(warning.map(|at| square_warning(at % 1., k)))
                    .child(slice(if self.fixed { 46. } else { 48. })).children(ring(50.))
                    .children(flash.map(|on| centered(whole, 48., k).border(ua(3. * k)).border_color(theme::WHITE.a(on)).bg(theme::WHITE.a(0.6 * on))))
                    .when(timed, |s| s.child(shade(div().absolute().right(u(if self.fixed { 0. } else { k })).bottom_0().size(u(23. * k)).center()
                        .bg(theme::REVAMP_BACKGROUND).border(ua(k)).border_color(theme::REVAMP_BORDER)).child(label())))
            }
            Outline::Rhomb => {
                body.child(centered(whole, 45. * SQRT2, k).child(rhomb_box(theme::TRANSPARENT, theme::WHITE.a(0.47), k).size_full()))
                    .child(centered(whole, 61., k).child(icon_in(&self.icon, shape, 61. * k)))
                    .children(warning.map(|at| {
                        let (on, thick) = pulse(at % 2.);
                        centered(whole, 51. * SQRT2, k).child(rhomb_box(theme::WHITE.a(0.47 * on), theme::WHITE.a(on), thick * k).size_full())
                    }))
                    .child(slice(43. * SQRT2))
                    .children(flash.map(|on| centered(whole, 49. * SQRT2, k).child(rhomb_box(theme::WHITE.a(0.6 * on), theme::WHITE.a(on), 3. * k).size_full())))
                    .children(warning.map(|at| {
                        // A second edge that grows out of the skill.
                        let at = at % 2.;
                        let on = if at < 0.2 { out(at / 0.1) } else { 1. - out((at - 0.2) / 0.4) };
                        centered(whole, 49. * SQRT2 * (1. + 0.35 * out(at / 0.7)), k).child(rhomb_box(theme::WHITE.a(0.33 * on), theme::WHITE.a(on), k).size_full())
                    }))
                    .when(timed, |s| s.child(div().absolute().left(u(21. * k)).bottom(u(6. * k)).size(u(23. * k)).center()
                        .child(rhomb_glow(23. * SQRT2 * k, theme::BLACK.a(0.25)))
                        .child(centered(23., 23. * SQRT2, k).child(rhomb_box(theme::REVAMP_BACKGROUND, theme::REVAMP_BORDER, k).size_full())).child(label())))
                    .children(ring(61.))
            }
        }
    }
}
/// WPF's `QuadraticEase`, which slows down at the end.
fn out(part: f32) -> f32 { let rest = 1. - part.clamp(0., 1.); 1. - rest * rest }
/// How visible the blinking edge is and how thick, `at` seconds into its turn (`WarnGlow`).
fn pulse(at: f32) -> (f32, f32) {
    let on = if at < 0.1 { out(at / 0.1) } else { 1. - out((at - 0.1) / 0.6) };
    (on, 2. + 4. * on)
}
/// WPF's `BounceEase`: three bounces that get smaller towards the end.
fn bounce(part: f32) -> f32 {
    // Bounces last 1, 2, 4 and then half of 8 units, seen from the end.
    let (mut rest, mut length) = ((1. - part.clamp(0., 1.)) * 11., 1.);
    while rest > length && length < 8. { rest -= length; length *= 2.; }
    let middle = if length == 8. { 4. } else { length / 2. };
    let away = (rest - middle) / middle;
    1. - (1. - away * away) * length / 8.
}
/// The blinking edge of a square skill, which also shakes (`WarnGlow`, `WarnShake`).
fn square_warning(at: f32, k: f32) -> Div {
    let (on, thick) = pulse(at);
    let angle = -5. * if at < 0.1 { out(at / 0.1) } else { 1. - bounce((at - 0.1) / 0.9) };
    centered(54., 40., k).glow(theme::WHITE.a(0.5 * on), 20. * k).child(shape(move |bounds, window| {
        let thick = thick * k * unit(window);
        let corners = |inset: f32| {
            let (c, reach, turn) = (bounds.center(), f32::from(bounds.size.width) / 2. - inset, angle * PI / 180.);
            [(-1., -1.), (1., -1.), (1., 1.), (-1., 1.)].map(|(x, y): (f32, f32)| c + point(px(reach * (x * turn.cos() - y * turn.sin())), px(reach * (x * turn.sin() + y * turn.cos()))))
        };
        paint_polygon(window, &corners(0.), theme::WHITE.a(0.13 * on));
        paint_line(window, &corners(thick / 2.), thick, true, theme::WHITE.a(on));
    }).size_full())
}
/// The white ring of a reset, with its glow.
fn shape_ring(square: bool, thickness: f32) -> Canvas<()> {
    shape(move |bounds, window| {
        let unit = unit(window);
        let thick = (thickness * unit).min(f32::from(bounds.size.width) / 2.);
        let glow = BoxShadow { color: theme::WHITE.a(0.4 * (thickness / 10.).min(1.)).into(), offset: Point::default(), blur_radius: px(10. * unit), spread_radius: px(0.), inset: false };
        window.paint_drop_shadows(bounds, Corners::all(if square { px(0.) } else { bounds.size.width / 2. }), &[glow]);
        if square {
            window.paint_quad(quad(bounds, px(0.), theme::TRANSPARENT, px(thick), theme::WHITE, BorderStyle::Solid));
        } else { paint_arc(window, bounds, 0., 360., thick, theme::WHITE); }
    })
}
/// A soft glow in the shape of a rhomb `side` wide: a few see-through ones around each other, as GPUI only blurs boxes.
fn rhomb_glow(side: f32, color: Color) -> Div {
    div().cover().center().child(shape(move |bounds, window| {
        let step = 1.6 * unit(window);
        for i in 1..=4 { paint_polygon(window, &rhomb(bounds, -step * i as f32), color.a(0.3)); }
    }).flex_none().size(u(side)))
}
/// Part of a rhomb's edge between two angles, with its glow (`Arc` with `Rhomb`).
fn rhomb_arc(start: f32, end: f32, thickness: f32) -> Canvas<()> {
    shape(move |bounds, window| {
        if end - start < 0.1 { return; }
        let thickness = thickness * unit(window);
        let (center, reach) = (bounds.center(), f32::from(bounds.size.width) / 2. - thickness / 2.);
        let edge = |degrees: f32| {
            let (x, y) = ((degrees * PI / 180.).sin(), -(degrees * PI / 180.).cos());
            let far = reach / (x.abs() + y.abs());
            center + point(px(x * far), px(y * far))
        };
        let mut points = vec![edge(start)];
        points.extend([90., 180., 270.].into_iter().filter(|corner| *corner > start && *corner < end).map(edge));
        points.push(edge(end));
        for (wider, opacity) in [(4., 0.12), (2.3, 0.2)] { paint_line(window, &points, thickness * wider, false, EFFECT_GLOW.a(opacity)); }
        paint_line(window, &points, thickness, false, EFFECT);
    })
}

/// The small round button at the corner of a skill. It appears when the mouse comes to the top of the skill and stays until the mouse leaves it.
#[derive(IntoElement)]
struct CornerButton { k: f32, name: &'static str, inset: f32, color: Color, tip: &'static str, clicked: std::rc::Rc<dyn Fn(&mut Tcc)> }
impl RenderOnce for CornerButton {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let open = window.use_keyed_state("corner", cx, |_, _| false);
        let set = |open: &Entity<bool>, when: bool| {
            let open = open.clone();
            move |inside: &bool, _: &mut Window, cx: &mut App| if *inside == when { open.update(cx, |open, cx| if *open != when { *open = when; cx.notify(); }) }
        };
        let (k, clicked) = (self.k, self.clicked);
        div().cover()
            .child(div().id("inside").cover().on_hover(set(&open, false)))
            .child(div().id("top").absolute().top_0().left_0().right_0().h(u(20. * k)).on_hover(set(&open, true)))
            .when(*open.read(cx), |s| s.child(div().id("button").absolute().top_0().right_0().size(u(20. * k)).rounded_full().bg(self.color).drop_shadow().center().cursor_pointer()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(move |_, _, cx| crate::hub::with(cx, |t| clicked(t))).tip(self.tip)
                .child(icon(self.name, theme::WHITE).size(u((20. - 2. * self.inset) * k)))))
    }
}

thread_local! { static WAKES: RefCell<HashSet<EntityId>> = RefCell::default(); }
/// Draw this window again after `ms`. Many skills asking at once cause a single draw.
fn wake(ms: u64, window: &Window, cx: &mut App) {
    let view = window.current_view();
    if !WAKES.with_borrow_mut(|wakes| wakes.insert(view)) { return; }
    cx.spawn(async move |cx| {
        cx.background_executor().timer(Duration::from_millis(ms)).await;
        WAKES.with_borrow_mut(|wakes| wakes.remove(&view));
        cx.update(|cx| cx.notify(view));
    }).detach();
}

#[cfg(test)]
mod tests {
    use super::{bounce, pulse};
    #[test]
    fn the_shake_ends_where_it_began() {
        // The fall takes 4 of the 11 units; the first bounce is half as high.
        assert!((bounce(4. / 11.) - 1.).abs() < 1e-4 && (bounce(6. / 11.) - 0.5).abs() < 1e-4);
        assert!(bounce(0.).abs() < 1e-4 && (bounce(1.) - 1.).abs() < 1e-4);
        assert!((0..=100).all(|i| (0. ..=1.).contains(&bounce(i as f32 / 100.))));
        assert_eq!(pulse(0.1), (1., 6.));
        assert_eq!(pulse(0.9), (0., 2.));
    }
}
