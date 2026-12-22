//! The party and raid window (`GroupWindow`): the members by role or in one column, how many there are, and the leader's buttons.
use crate::{anim::Glide, draw::*, frame::*, hub, parts::abnormality::indicator, theme::{self, Color}, ui::*};
use gpui::{prelude::*, *};
use std::{f32::consts::SQRT_2, time::{Duration, Instant}};
use toolbox_tcc::{buffs, enums::{Class, GroupHpLabelMode, GroupWindowLayout, Laurel, ReadyStatus, Role}, game::User, group::{self, Shown}, player_menu,
    AbnormalityDuration, Tcc, WindowId};

const ORANGE: Color = Color::rgb(0xFFA500);
const RED: Color = Color::rgb(0xFF0000);
/// Columns start anew below this.
const MAX_HEIGHT: f32 = 500.;
/// The buttons stay this long after the mouse left.
const LINGER: Duration = Duration::from_millis(500);
/// Members in danger pulse once in this time, for `PULSE_MS` (`Pulse`).
const PULSE_EVERY_MS: i64 = 2000;
const PULSE_MS: i64 = 400;

pub struct View { inside: bool, left: Option<Instant>, commands: Glide }
impl Widget for View {
    const TITLE: &'static str = "Group window";
    const GAPS: bool = true;
    fn new(_: WindowId, _: &mut Context<Frame<Self>>) -> Self { Self { inside: false, left: None, commands: Glide::at(0.) } }
    fn render(&mut self, t: &mut Tcc, _: &mut Window, cx: &mut Context<Frame<Self>>) -> AnyElement {
        if self.left.is_some_and(|at| at.elapsed() >= LINGER) { self.left = None; }
        self.commands.go(if self.inside || self.left.is_some() { 1. } else { 0. }, 300);
        let visible = if hub::is_fixture(cx) { 1. } else { self.commands.value() };
        let (shown, s) = (group::shown(t), &t.settings.group_window_settings);
        let roles: &[Option<Role>] = match s.layout {
            GroupWindowLayout::RoleSeparated => &[Some(Role::Dps), Some(Role::Healer), Some(Role::Tank)],
            GroupWindowLayout::SingleColumn => &[None],
        };
        let columns: Vec<_> = roles.iter().flat_map(|role| columns(t.group.column(*role), shown)).collect();
        let drag = |part: Div, cx: &mut Context<Frame<Self>>| solid(part).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| this.start_drag(cx)));
        div().id("group").flex().items_start().ml(u(4.)).my(u(15.))
            .on_hover(cx.listener(|this, inside: &bool, _, cx| {
                this.widget.inside = *inside;
                this.widget.left = (!inside).then(Instant::now);
                cx.notify();
            }))
            .children(columns.into_iter().map(|column| div().col().flex_none().children(column.into_iter().map(|user| drag(member(user, t, shown), cx)
                .flex_none()))))
            .when(!t.group.members.is_empty(), |all| all
                .when(s.show_details, |all| all.child(drag(numbers(t), cx).flex_none().ml(u(10.))))
                .child(div().flex_none().ml(u(4.)).opacity(visible).map(|place| {
                    let commands = commands(group::am_i_leader(t));
                    if visible > 0.01 { place.child(drag(commands, cx)) } else { place.invisible().child(commands) }
                })))
            .into_any_element()
    }
    fn animating(&self, t: &Tcc) -> Option<u64> {
        if self.commands.running() { return Some(33); }
        let shown = group::shown(t);
        let linger = self.left.map(|at| LINGER.saturating_sub(at.elapsed()).as_millis() as u64 + 1);
        let pulse = t.group.members.iter().any(|m| m.visible && (m.has_aggro || !m.alive)).then(|| {
            let phase = t.now.rem_euclid(PULSE_EVERY_MS);
            if phase < PULSE_MS { 50 } else { (PULSE_EVERY_MS - phase) as u64 }
        });
        // Only the times left count down, once a second; slices that move need more.
        let effects = t.group.members.iter().filter(|m| m.visible).flat_map(|m| {
            let (buffs, debuffs) = (if shown.buffs { &m.buffs[..] } else { &[] }, if shown.debuffs { &m.debuffs[..] } else { &[] });
            buffs.iter().chain(debuffs)
        }).filter(|effect| !effect.is_hidden && !effect.endless() && effect.left_ms(t.now) > 0)
            .map(|effect| if effect.animated && effect.left_ms(t.now) <= 20_000 { 100 } else { 900 }).min();
        [linger, pulse, effects].into_iter().flatten().min()
    }
    fn hidden(&self, t: &Tcc) -> bool { t.group.members.is_empty() }
    fn scene(t: &mut Tcc, name: &str) { scene::fill(t, name); }
}

// ---- where everyone goes
/// The space of one icon with an effect: `(side, step to the right, step down)`.
fn effect_size(compact: bool) -> (f32, f32, f32) { if compact { (20., 14., 27.) } else { (28., 22., 33.4) } }
/// How wide a member is, and how big the class sign.
fn member_size(compact: bool) -> (f32, f32) { if compact { (145., 34.) } else { (175., 44.) } }
fn per_row(compact: bool) -> usize { (member_size(compact).0 / effect_size(compact).1) as usize }
fn height(user: &User, shown: Shown) -> f32 {
    let rows = |on: bool, effects: &[AbnormalityDuration]| if on { effects.iter().filter(|e| !e.is_hidden).count()
        .div_ceil(per_row(shown.compact)) } else { 0 };
    let base = member_size(shown.compact).1 + if shown.compact { 0. } else { 10. };
    base + effect_size(shown.compact).2 * (rows(shown.buffs, &user.buffs) + rows(shown.debuffs, &user.debuffs)) as f32
}
/// Fill one column after the other from the top (a vertical `WrapPanel`).
fn columns(users: Vec<&User>, shown: Shown) -> Vec<Vec<&User>> {
    let (mut columns, mut used) = (vec![], f32::MAX);
    for user in users {
        let height = height(user, shown);
        if used + height > MAX_HEIGHT { columns.push(vec![]); used = 0.; }
        used += height;
        if let Some(column) = columns.last_mut() { column.push(user); }
    }
    columns
}

// ---- one member
fn member(user: &User, t: &Tcc, shown: Shown) -> Div {
    let s = &t.settings.group_window_settings;
    let compact = shown.compact;
    let (width, side) = member_size(compact);
    let far = !user.in_range && !t.game.is_me_id(user.player_id, user.server_id);
    let id = group::id(user);
    let (name, server, level, class) = (user.name.clone(), user.server_id, user.level as i32, user.class);
    let effects = |name: &'static str, on: bool, effects: &[AbnormalityDuration], up: f32| {
        let (size, step, down) = effect_size(compact);
        let row = buffs::row(if on { effects } else { &[] });
        div().relative().left(u(if compact { 10. } else { 25. })).top(u(-up))
            .children(row.chunks(per_row(compact)).map(|row| div().flex().h(u(down)).children(row.iter().map(|effect| {
                let icon = indicator((name, effect.abnormality.id as usize), effect, size, t);
                div().flex_none().w(u(step)).when(compact, |s| s.pt(u(6.))).child(icon)
            }))).collect::<Vec<_>>())
    };
    let level_size = if compact { 10. } else { 12. };
    let name_size = if compact { 12. } else { 14. };
    // The name stands in the middle of what the bars leave free.
    let bars_height = bars_height(user, shown);
    let line = side - (bars_height - 3.) + if compact { 0. } else { -4. };
    div().w(u(width)).map(|s| if compact { s.mx(u(2.)) } else { s.mx(u(4.)).mt(u(4.)).mb(u(6.)) })
        .opacity(if !far { 1. } else if compact { 0.7 } else { 0.5 })
        .child(div().id(("member", ((id.0 as u64) << 32 | id.1 as u64) as usize)).relative().h(u(side))
            .on_hover(move |inside, _, cx| { let inside = *inside; hub::with(cx, |t| group::hover(t, id, inside)); })
            .on_mouse_down(MouseButton::Right, press(move |t| player_menu::open(t, &name, server, level, class)))
            .when(user.online, |s| s.child(bars(user, shown).absolute().left(u(side - 2.)).right(u(3.)).bottom(u(7.)).h(u(bars_height)))
                .children(label(user, shown, label_mode(t)).map(|label| div().absolute().left(u(side - 2.)).right(u(3.)).bottom(u(7.))
                    .h(u(bars_height)).center().child(label))))
            .child(div().id("name").absolute().left(u(side + 3.)).right_0().top(u(-2.)).h(u(line)).flex().items_center().gap(u(3.))
                .tip_with(move |t| about(t, id))
                .child(shadowed(user.level.to_string()).flex_none().text_size(u(level_size)).text_color(theme::WHITE.a(0.4)))
                .child(clipped(&user.name).flex_1().min_w_0().text_size(u(name_size)).text_color(theme::WHITE.a(0.8))))
            .child(sign(user, t, side, compact))
            .when(user.awakened && s.show_awaken_icon && !compact, |s| s.child(div().id("awakened").absolute().left(u(side - 8.))
                .top(u(side / 2. - 6.)).w(u(6.)).h(u(12.)).tip("Awakened")
                .child(polygon(&[(0., 0.), (1., 0.5), (0., 1.)], ORANGE).size_full())))
            .when(user.is_leader, |s| s.child(gem(7., 14., ORANGE, theme::REVAMP_BORDER, 1.))
                .child(div().absolute().left_0().top_0().size(u(14.)).center().child(icon("Crown", theme::REVAMP_BACKGROUND).size(u(8.)))))
            .children(ready(user.ready))
            .when(user.is_rolling, |s| s.child(roll(user))))
        .child(effects("buff", shown.buffs, &user.buffs, if compact { 2. } else { 4. }))
        .child(effects("debuff", shown.debuffs, &user.debuffs, 0.))
}
fn label_mode(t: &Tcc) -> GroupHpLabelMode { t.settings.group_window_settings.hp_label_mode }
/// A rhomb around the middle of a box of `side`, as wide as a `square` standing on its corner.
fn gem(middle: f32, square: f32, fill: Color, edge: Color, thickness: f32) -> Div {
    let size = square * SQRT_2;
    div().absolute().left(u(middle - size / 2.)).top(u(middle - size / 2.)).size(u(size)).child(rhomb_box(fill, edge, thickness).size_full())
}
/// The class in its rhomb, with laurel, aggro and death.
fn sign(user: &User, t: &Tcc, side: f32, compact: bool) -> Div {
    let color = theme::role(t.group.role(user));
    let phase = t.now.rem_euclid(PULSE_EVERY_MS).min(PULSE_MS) as f32 / PULSE_MS as f32;
    let pulse = 1. + 0.1 * (phase * std::f32::consts::PI).sin();
    let alarm = |fill: Color, edge: Color| {
        let square = (side - 8.) * pulse;
        // Wide faint edges make the glow.
        div().cover().child(gem(side / 2., square + 3., theme::TRANSPARENT, edge.a(0.14), 9.))
            .child(gem(side / 2., square + 1.5, theme::TRANSPARENT, edge.a(0.22), 6.))
            .child(gem(side / 2., square, fill, edge, 3.))
    };
    let class = side - if compact { 18. } else { 22. };
    let laurel = match user.laurel {
        Laurel::Bronze => "bronze", Laurel::Silver => "silver", Laurel::Gold => "gold", Laurel::Diamond => "diamond", Laurel::Champion => "champion", _ => "",
    };
    let out = if compact { 3. } else { 7. };
    let half = side / 2.;
    div().absolute().left_0().top_0().size(u(side))
        .child(gem(half, side - 10., theme::REVAMP_BACKGROUND, if compact { theme::REVAMP_BORDER } else { color.a(0.3) }, 2.))
        .child(gem(half, side - if compact { 12. } else { 14. }, color.a(if compact { 0.1 } else { 0.2 }), color, 1.))
        .when(user.has_aggro, |s| s.child(alarm(Color::argb(0x40FF_A500), ORANGE)))
        .when(!user.alive, |s| s.child(alarm(Color::rgb(0x660000), RED)))
        .when(t.settings.group_window_settings.show_laurels && !laurel.is_empty(), |s| s
            .child(picture(&format!("Icon_Laurels/{laurel}_kr_bottom.png")).absolute().left(u(-out - 0.6)).top(u(-out + 1.)).size(u(side + 2. * out))))
        .child(div().cover().center().opacity(if user.online { 1. } else { 0.3 })
            .child(div().absolute().left(u(half - 3.)).top(u(half - 3.)).size(u(6.)).rounded_full().glow(theme::CLASS_GLOW.a(0.35), 10.))
            .child(icon(&format!("Class{}", user.class.name()), Color::rgb(0xEEEEEE)).size(u(class))))
}
fn ready(ready: ReadyStatus) -> Option<Div> {
    let (color, name) = match ready {
        ReadyStatus::None => return None,
        ReadyStatus::Ready => (theme::LIGHT_GREEN, "Confirm"), ReadyStatus::NotReady => (theme::HP, "Close"), ReadyStatus::Undefined => (theme::GOLD, "Minimize"),
    };
    Some(div().absolute().left_0().top_0().size(u(16.)).child(gem(8., 16., color, theme::BLACK.a(0.4), 0.8)).child(div().cover().center()
        .child(icon(name, theme::BLACK).size(u(10.)))))
}
fn roll(user: &User) -> impl IntoElement {
    let result = match user.roll_result { -1 => "x".into(), 0 => "-".into(), result => result.to_string() };
    div().absolute().right_0().top(u(-1.)).w(u(30.)).h(u(17.)).center().overflow_hidden().rounded(u(2.)).bg(if user.is_winning { theme::GOLD } else {
        theme::WHITE }).drop_shadow()
        .text_size(u(12.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::BLACK).child(result)
        .with_animation("roll", Animation::new(Duration::from_millis(100)), |s, part| s.w(u(30. * part)))
}
/// A name that ends in dots where the room does, with a shadow.
fn clipped(text: &str) -> Div {
    let text = SharedString::from(text.to_owned());
    let line = || div().w_full().truncate().child(text.clone());
    div().relative().child(line().absolute().left(px(1.)).top(px(1.)).text_color(theme::BLACK.a(0.55))).child(line().absolute().left_0().top(px(1.))
        .text_color(theme::BLACK.a(0.35))).child(line())
}
/// Where someone is, next to the mouse. It covers the grey box every tooltip starts with.
fn about(t: &mut Tcc, id: group::Id) -> AnyElement {
    let Some(user) = t.group.get(id) else { return div().into_any_element() };
    div().mx(px(-8.)).my(px(-5.)).relative().min_h(px(24.)).pl(px(10.)).pr(px(15.)).py(px(5.)).rounded(px(5.)).bg(Color::rgb(0x555566)).drop_shadow()
        .row().gap(px(6.))
        .when(user.online, |s| s.child(icon("MapMarker", theme::WHITE.a(0.4)).size(px(12.))).child(div().text_color(theme::WHITE.a(0.47))
            .child(user.location.clone())))
        .child(div().absolute().top_0().bottom_0().right_0().w(px(5.)).rounded_r(px(3.)).bg(theme::class(user.class))).into_any_element()
}

// ---- bars
/// Every bar that is on: how full, how high, and its colours.
fn bar_list(user: &User, shown: Shown) -> Vec<(f32, f32, [(f32, Color); 2])> {
    let mut bars = vec![];
    let hp = if user.is_debuffed() { [(0.2, theme::HP_DEBUFF), (0.98, theme::HP_DEBUFF_LIGHT)] } else { [(0.2, theme::HP), (0.98, theme::HP_LIGHT)] };
    if shown.hp { bars.push((user.hp_factor() as f32, if shown.compact { 3. } else { 7. }, hp)); }
    if shown.mp { bars.push((user.mp_factor() as f32, if shown.compact { 2. } else { 3. }, [(0., theme::MP), (0.98, theme::MP_LIGHT)])); }
    if shown.st && !shown.compact && group::has_stamina(user.class) {
        // `ClassToReColorConverter`.
        let color = match user.class { Class::Gunner => theme::WILLPOWER, Class::Brawler => theme::RAGE, Class::Ninja => theme::ARCANE, _ => theme::WHITE };
        bars.push((user.st_factor() as f32, 3., [(0., color), (0.98, color)]));
    }
    bars
}
fn bars_height(user: &User, shown: Shown) -> f32 {
    let bars = bar_list(user, shown);
    4. + bars.iter().map(|(_, height, _)| height).sum::<f32>() + bars.len().saturating_sub(1) as f32
}
/// The slanted box with the bars (`Skew45`).
fn bars(user: &User, shown: Shown) -> Canvas<()> {
    let bars = bar_list(user, shown);
    shape(move |bounds, window| {
        let k = unit(window);
        let (w, h) = (f32::from(bounds.size.width) / k, f32::from(bounds.size.height) / k);
        let at = |x: f32, y: f32| bounds.origin + point(px((x + h / 2. - y) * k), px(y * k));
        let mut part = |left: f32, top: f32, right: f32, bottom: f32, color: Background|
            paint_polygon(window, &[at(left, top), at(right, top), at(right, bottom), at(left, bottom)], color);
        part(0., 0., w, h, theme::BLACK.a(0.333).into());
        for (left, top, right, bottom) in [(0., 0., w, 1.), (0., h - 1., w, h), (0., 1., 2., h - 1.), (w - 2., 1., w, h - 1.)] {
            part(left, top, right, bottom, theme::REVAMP_BORDER.into()); }
        let (mut top, start, length) = (2., 3., w - 6.);
        for (full, height, [from, to]) in &bars {
            let end = start + length * full.clamp(0., 1.);
            if end > start {
                part(start, top, end, top + height, linear_gradient(90., linear_color_stop(Hsla::from(from.1), from.0),
                    linear_color_stop(Hsla::from(to.1), to.0)));
                part(end - (end - start) * 0.015, top, end, top + height, theme::WHITE.a(0.8).into());
            }
            top += height + 1.;
        }
    })
}
fn label(user: &User, shown: Shown, mode: GroupHpLabelMode) -> Option<Div> {
    if !shown.hp || shown.compact { return None; }
    let (text, width) = match mode {
        GroupHpLabelMode::None => return None,
        GroupHpLabelMode::Percentage => (format!("{:.0}%", user.hp_factor() * 100.), 26.),
        GroupHpLabelMode::Amount => (user.hp.to_string(), 38.),
    };
    Some(div().relative().center().text_size(u(13.)).line_height(u(14.)).whitespace_nowrap()
        .text_color(theme::WHITE.a(if mode == GroupHpLabelMode::Amount { 0.67 } else { 0.6 }))
        .map(|s| if mode == GroupHpLabelMode::Amount { s.font_weight(FontWeight::SEMIBOLD) } else { s.font_family(NOTO) })
        .child(div().absolute().w(u(width)).h(u(5.)).rounded_full().bg(theme::BLACK.a(0.45)).glow(theme::BLACK.a(0.7), 6.))
        .child(div().relative().child(text)))
}

// ---- next to the members
fn panel() -> Div { div().rounded(u(5.)).bg(theme::REVAMP_BACKGROUND.a(0.85)).border_1().border_color(theme::REVAMP_BORDER.a(0.85)) }
fn numbers(t: &Tcc) -> Div {
    let line = |id: &'static str, name: &str, color: Color, count: usize| div().id(id).row().my(u(2.)).gap(u(6.)).tip(id)
        .child(icon(name, color).size(u(15.))).child(div().text_size(u(12.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::WHITE.a(0.67))
            .child(count.to_string()));
    panel().w(u(46.)).px(u(5.)).py(u(1.))
        .child(line("Total members", "Users", theme::SILVER, t.group.members.len()))
        .child(line("Alive members", "Heart", theme::HP, t.group.alive_count()))
        .when(t.group.raid, |s| s.child(line("Ready members", "CheckCircle", theme::LIGHT_GREEN, t.group.ready_count())))
}
fn commands(leader: bool) -> Div {
    let white = Color::rgb(0xF5F5F5);
    let button = |name: &'static str, tip: &'static str, picture: &str, color: Color, change: fn(&mut Tcc)| div().id(name).row().gap(u(8.)).p(u(8.))
        .cursor_pointer()
        .text_size(u(14.)).font_weight(FontWeight::SEMIBOLD).text_color(white).whitespace_nowrap().hover(|s| s.bg(theme::WHITE.a(0.07))).tip(tip)
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()).on_click(act(change))
        .child(icon(picture, color).size(u(18.))).child(name);
    let rule = || div().flex_1().h(px(1.)).bg(theme::WHITE.a(0.07));
    panel().col().overflow_hidden()
        .child(div().row().gap(u(4.)).mx(u(8.)).my(u(4.)).text_size(u(12.)).text_color(theme::WHITE.a(0.33)).whitespace_nowrap()
            .child(icon("Users", theme::WHITE.a(0.33)).size(u(14.))).child("Group commands"))
        .child(div().flex().my(u(1.)).child(rule()))
        .child(button("Loot window", "Show loot window", "Loot", white, group::show_loot))
        .child(button("Buffs settings", "Configure buffs", "Settings", white, group::configure))
        .child(button("Leave group", "Leave party", "RemoveCircle", theme::HP, group::leave))
        .when(leader, |s| s.child(div().row().my(u(2.)).px(u(5.)).gap(u(5.)).child(rule()).child(icon("Crown", ORANGE).size(u(8.))).child(rule()))
            .child(button("Reset instance", "Reset instance", "Reload", white, group::reset_instance))
            .child(button("Disband group", "Disband", "Disband", theme::HP, group::disband)))
}

mod scene {
    use super::*;
    const CLASSES: [Class; 10] = [Class::Warrior, Class::Priest, Class::Lancer, Class::Gunner, Class::Ninja, Class::Mystic, Class::Archer, Class::Valkyrie, Class::Brawler, Class::Reaper];
    const NAMES: [&str; 10] = ["Elinu", "Saleron.Priest", "Wall", "Boom", "Shuriken", "Thrall.Of.Protection", "Bow", "Runemark", "Fists", "Shrouded"];
    pub fn fill(t: &mut Tcc, name: &str) {
        let (raid, now) = (name.contains("raid"), t.now);
        let size = if raid { 30 } else if name.contains("seven") { 7 } else { 5 };
        t.game.server.region = "EU".into();
        (t.game.me.name, t.game.me.player_id) = (NAMES[0].into(), 1);
        t.group.raid = raid;
        for at in 0..size {
            let mut user = User { player_id: at as u32 + 1, entity_id: at as u64 + 101, name: NAMES[at % 10].into(),
                class: CLASSES[at % 10], level: 70, online: true, alive: true,
                in_range: at != 3, visible: true, awakened: at % 2 == 0, is_leader: at == 0, max_hp: 180_000, hp: 180_000 - 13_000 * (at as i64 % 11), max_mp: 100, mp: 90 - (at as i32 * 17) % 80,
                max_st: 1000, st: 700, location: "Velika ch.2".into(), ..User::default() };
            user.laurel = [Laurel::Champion, Laurel::Diamond, Laurel::Gold, Laurel::Silver, Laurel::Bronze][at % 5];
            for effect in 0..at * 2 { let effect = super::super::buffs::scene::effect(effect, now);
                if effect.abnormality.is_debuff() { &mut user.debuffs } else { &mut user.buffs }.push(effect); }
            if at == 2 { user.has_aggro = true; }
            if at == 4 { user.debuff_ids.push(1); }
            if name.contains("trouble") && at == 1 { user.alive = false; user.hp = 0; }
            if name.contains("trouble") && at == 4 { user.set_online(false); }
            if name.contains("ready") { user.ready = [ReadyStatus::Ready, ReadyStatus::NotReady, ReadyStatus::Undefined][at % 3]; }
            if name.contains("roll") { (user.is_rolling, user.roll_result, user.is_winning) = (true, [77, 0, -1, 12, 100][at % 5], at == 4); }
            t.group.members.push(user);
        }
        let s = &mut t.settings.group_window_settings;
        s.show_laurels = name.contains("laurel");
        if name.contains("stamina") { s.hide_st_threshold = 7; }
        if name.contains("single") { s.layout = GroupWindowLayout::SingleColumn; }
        if name.contains("amount") { s.hp_label_mode = GroupHpLabelMode::Amount; }
        if name.contains("full") { (s.hide_hp_threshold, s.hide_mp_threshold, s.hide_debuffs_threshold) = (30, 30, 30); }
    }
}

#[cfg(test)]
mod tests {
    use super::{columns, height, Shown, User};
    #[test]
    fn a_raid_fills_several_columns() {
        let shown = Shown { hp: true, mp: true, st: false, buffs: true, debuffs: true, compact: true };
        let users = vec![User::default(); 30];
        let filled = columns(users.iter().collect(), shown);
        assert_eq!(filled.iter().map(Vec::len).collect::<Vec<_>>(), [14, 14, 2]);
        assert!(columns(vec![], shown).is_empty());
        assert_eq!(height(&users[0], Shown { compact: false, ..shown }), 54.);
    }
}
