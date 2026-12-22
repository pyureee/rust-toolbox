//! The menu of a player whose name was clicked (`PlayerMenuWindow`).
use super::lfg::rhomb_sign;
use crate::{anim::Glide, dialog::*, draw, frame, hub::{self, Hub}, native::{self, Handle, Rect}, theme::{self, Color}, ui::*};
use gpui::{prelude::*, *};
use std::{collections::HashMap, time::{Duration, Instant}};
use toolbox_tcc::{enums::Class, player_menu::{self, Button}, Tcc, WindowId};

/// The buttons in groups with lines between them. The last group also gets "fps-utils" and always has its line.
const GROUPS: [&[Button]; 4] = [
    &[Button::Inspect, Button::Whisper, Button::Friend, Button::Block], &[Button::PartyInvite, Button::Powers, Button::Delegate, Button::Kick],
    &[Button::GuildInvite, Button::GuildMaster, Button::GuildKick], &[Button::Runs],
];
/// Room around the menu for its shadow.
const MARGIN: f32 = 15.;

#[derive(Default)]
pub struct View {
    /// Where the second click is asked for: a red circle grows from the first one (`Ripple`).
    ripples: HashMap<Button, (Point<Pixels>, Glide)>,
    /// The buttons of the "fps-utils" mod.
    fps: bool,
    since: Option<Instant>,
    watch: Watch,
    /// While the menu is open no other window is raised over it.
    on_top: bool,
    /// Counts openings, so that an older watcher ends.
    opened: u32,
    scale: f32,
}
/// What the mouse did since the menu opened.
#[derive(Default)]
struct Watch { start: (i32, i32), menu_at: Option<Rect>, runs_at: Option<Rect>, released: bool, entered: bool, in_runs: bool }

impl Dialog for View {
    const TITLE: &'static str = "Player";
    const PLACEMENT: Placement = Placement::Mouse;
    const FOCUS: bool = false;
    fn new(_: WindowId, _: &mut Window, _: &mut Context<Sheet<Self>>) -> Self { Self::default() }
    fn shown(&mut self, window: &mut Window, cx: &mut Context<Sheet<Self>>) {
        self.ripples.clear();
        self.fps = false;
        if hub::is_fixture(cx) { return; }
        if !std::mem::replace(&mut self.on_top, true) { frame::keep_order(cx, true); }
        (self.since, self.scale, self.opened) = (Some(Instant::now()), window.scale_factor(), self.opened.wrapping_add(1));
        self.watch = Watch { start: native::cursor(), ..Watch::default() };
        let opened = self.opened;
        // The menu never has the keyboard, so nobody tells it when the mouse is pressed elsewhere.
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_millis(33)).await;
            if !this.update(cx, |this, cx| this.dialog.opened == opened && this.dialog.look(cx)).unwrap_or(false) { break; }
        }).detach();
    }
    fn closed(&mut self, cx: &mut Context<Sheet<Self>>) {
        if std::mem::take(&mut self.on_top) { frame::keep_order(cx, false); }
        hub::with(cx, player_menu::close);
    }
    fn animating(&self, _: &Tcc) -> Option<u64> { (appear(self.since) < 1. || self.ripples.values().any(|(_, ripple)| ripple.running())).then_some(16) }
    fn render(&mut self, t: &mut Tcc, _: &mut Window, cx: &mut Context<Sheet<Self>>) -> AnyElement {
        let menu = &t.player_menu;
        let colors = match menu.class {
            Class::Priest | Class::Mystic => (theme::TCC_GREEN_GRADIENT0, theme::TCC_GREEN_GRADIENT1),
            Class::Brawler | Class::Lancer => (theme::TCC_NORMAL_GRADIENT0, theme::TCC_NORMAL_GRADIENT1),
            _ => (theme::TCC_YELLOW_GRADIENT0, theme::TCC_YELLOW_GRADIENT1),
        };
        let head = div().relative().flex().p(u(5.)).bg(theme::BLACK.a(0.13))
            .child(div().relative().flex_none().size(u(48.)).when(menu.class != Class::None, |s| s
                .child(rhomb_sign(48., colors, Color::rgb(0x444455), menu.class.svg()).absolute().left(u(-9.9)).top(u(-12.9)))))
            .child(div().ml(u(15.)).mr(u(5.)).min_w(u(100.))
                .child(div().text_size(u(14.)).font_weight(FontWeight::SEMIBOLD).whitespace_nowrap().child(menu.name.clone()))
                .child(div().flex().flex_wrap().w(u(100.)).min_h(u(18.)).text_size(u(11.)).text_color(theme::WHITE.a(0.6))
                    .when(menu.level > 0, |s| s.child("lv.\u{a0}").child(div().font_weight(FontWeight::SEMIBOLD).text_color(theme::WHITE).child(format!("{}\u{a0}\u{a0}", menu.level))))
                    .children(menu.info.split(' ').map(|word| format!("{word}\u{a0}")))));
        let mut list = div().relative().col();
        for (index, group) in GROUPS.iter().enumerate() {
            let buttons: Vec<_> = group.iter().filter(|b| player_menu::is_shown(t, **b)).map(|b| self.button(t, *b, cx)).collect();
            if index > 0 && (index == 3 || !buttons.is_empty()) { list = list.child(line()); }
            list = list.children(buttons);
        }
        let fps = player_menu::is_shown(t, Button::HidePlayer);
        if fps {
            list = list.child(row("fps", "Settings", theme::WHITE, "fps-utils", None).child(more())
                .on_click(cx.listener(|this, _, _, cx| { this.dialog.fps ^= true; hub::with(cx, player_menu::close_runs); cx.notify(); })));
        }
        let side = (fps && self.fps).then(|| {
            let buttons = [Button::HidePlayer, Button::ShowPlayer].map(|b| self.button(t, b, cx));
            div().flex_none().ml(u(5.)).col().bg(theme::REVAMP_BACKGROUND.a(0.95)).glow(theme::BLACK.a(0.5), 14.).children(buttons)
        });
        div().p(u(MARGIN)).flex().items_end().opacity(appear(self.since))
            .child(div().relative().flex_none().col().p(px(1.)).bg(theme::REVAMP_BACKGROUND.a(0.8)).glow(theme::BLACK.a(0.5), 14.).child(head).child(list)
                .child(draw::shape(move |bounds, window| {
                    let unit = unit(window);
                    let edge = bounds.inset(px(unit / 2.));
                    draw::paint_line(window, &[edge.origin, edge.top_right(), edge.bottom_right(), edge.bottom_left()], unit, true, theme::gradient(135., colors.0, colors.1));
                }).cover()))
            .children(side).into_any_element()
    }
    fn scene(t: &mut Tcc, name: &str) {
        use toolbox_tcc::game::GroupMember;
        (t.settings.enable_player_menu, t.settings.last_language) = (true, "EU-EN".into());
        (t.game.connected, t.game.me.name) = (true, "Foglio".into());
        let (class, level, info) = match name { "unknown" => (Class::None, 0, ""), "lancer" => (Class::Lancer, 70, "Baraka Male"), _ => (Class::Priest, 70, "Castanic Female") };
        if name == "lancer" {
            let person = |name: &str, player_id, is_leader| GroupMember { name: name.into(), player_id, is_leader, ..GroupMember::default() };
            t.game.group.update(vec![person("Foglio", 1, true), person("Some.Player", 2, false)], true);
        }
        player_menu::open(t, "Some.Player", 0, level, class);
        t.player_menu.info = info.into();
        if name == "lancer" { player_menu::press(t, Button::Kick); }
    }
}
impl View {
    fn button(&self, t: &Tcc, button: Button, cx: &mut Context<Sheet<Self>>) -> Stateful<Div> {
        let red = theme::TCC_RED_GRADIENT1;
        let (sign, color) = match button {
            Button::Inspect | Button::ShowPlayer => ("Eye", theme::WHITE), Button::Whisper => ("ChatMessage", theme::WHITE), Button::Friend => ("Star", theme::WHITE),
            Button::Block => ("Block", red), Button::PartyInvite => ("AddUser", theme::CHAT_PARTY), Button::Powers => ("Achievements", theme::WHITE),
            Button::Delegate | Button::GuildMaster => ("DelegateLeader", theme::WHITE), Button::Kick | Button::GuildKick => ("RemoveUser", red),
            Button::GuildInvite => ("AddUsers", theme::CHAT_GUILD), Button::HidePlayer => ("Hide", theme::WHITE), Button::Runs => ("", theme::WHITE),
        };
        let ripple = player_menu::is_confirming(t, button).then(|| self.ripples.get(&button).map(|(from, grown)| (Some(*from), grown.value())).unwrap_or((None, 1.)));
        let ripple = ripple.map(|(from, grown)| draw::shape(move |bounds, window| {
            let from = from.unwrap_or(bounds.center());
            let reach = f32::from(from.x - bounds.left()).max(f32::from(bounds.right() - from.x)) + f32::from(bounds.size.height);
            let radius = px(reach * grown);
            let circle = Bounds::new(point(from.x - radius, from.y - radius), size(radius * 2., radius * 2.));
            window.paint_quad(fill(circle, theme::red_gradient()).corner_radii(radius));
        }));
        row(button as usize, sign, color, player_menu::label(t, button), ripple)
            .when(button == Button::Runs, |s| s.child(more()))
            .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                let mut grown = Glide::at(0.);
                grown.go(1., 650);
                this.dialog.ripples.entry(button).or_insert((event.position(), grown));
                if button == Button::Runs { this.dialog.fps = false; }
                hub::with(cx, |t| player_menu::press(t, button));
                cx.notify();
            }))
    }
    /// Follow the mouse while the menu is open. False once it is closed.
    fn look(&mut self, cx: &mut App) -> bool {
        let (open, runs_open) = { let tcc = hub::shared(cx); let t = hub::lock(&tcc); (t.player_menu.open, t.player_menu.runs_open) };
        if !open { return false; }
        let window = |id| cx.global::<Hub>().windows.get(&id).map(|w| w.native).filter(|w| w.is_visible()).and_then(|w| Some((w, w.rect()?)));
        let (menu, runs) = (window(WindowId::PlayerMenu), window(WindowId::Moongourd).filter(|_| runs_open));
        let Some((handle, menu)) = menu else { return true };
        let watch = &mut self.watch;
        let screen = native::screen_at(watch.start.0, watch.start.1);
        let mut settled = settle(handle, menu_place(watch.start, menu, screen), &mut watch.menu_at, cx);
        if let Some((handle, runs)) = runs { settled &= settle(handle, runs_place(menu, runs, screen, self.scale), &mut watch.runs_at, cx); } else { watch.runs_at = None; }
        if !settled { return true; }
        let ((x, y), down) = (native::cursor(), native::left_button_down());
        if runs.is_some_and(|(_, rect)| rect.contains(x, y)) {
            (watch.entered, watch.in_runs) = (true, true);
        } else if menu.contains(x, y) {
            watch.entered = true;
            // Back from the list to the menu closes only the list.
            if std::mem::take(&mut watch.in_runs) { hub::with(cx, player_menu::close_runs); }
        } else if watch.entered || down && watch.released { hub::with(cx, player_menu::close); }
        // The press that opened the menu doesn't count.
        self.watch.released |= !down;
        true
    }
}
/// Move a window to its place, once for every new place. True when it was there already.
fn settle(window: Handle, place: Rect, last: &mut Option<Rect>, cx: &App) -> bool {
    if last.replace(place) == Some(place) { return true; }
    window.place(place, cx);
    false
}
fn within(rect: Rect, screen: Rect) -> Rect {
    Rect { x: rect.x.min(screen.x + screen.w - rect.w).max(screen.x), y: rect.y.min(screen.y + screen.h - rect.h).max(screen.y), ..rect }
}
/// Right of the mouse; above it in the lower half of the screen (`ShowAndPosition`).
fn menu_place((x, y): (i32, i32), menu: Rect, screen: Rect) -> Rect {
    within(Rect { x: x + 20, y: if y > screen.y + screen.h / 2 { y - menu.h } else { y }, ..menu }, screen)
}
/// Next to the menu, on its left when there is no room on the right.
fn runs_place(menu: Rect, runs: Rect, screen: Rect, scale: f32) -> Rect {
    let inside = |units: f32| (units * scale) as i32;
    let right = menu.x + menu.w - inside(MARGIN - 5.);
    let x = if right + runs.w <= screen.x + screen.w { right } else { menu.x + inside(MARGIN - 5.) - runs.w };
    within(Rect { x, y: menu.y + inside(MARGIN - 5.), ..runs }, screen)
}
/// Windows that still have to move to their place show up a moment later.
pub(super) fn appear(since: Option<Instant>) -> f32 { since.map_or(1., |since| ((since.elapsed().as_secs_f32() - 0.07) / 0.15).clamp(0., 1.)) }
fn line() -> Div { div().flex_none().mx(u(10.)).h(px(1.)).bg(theme::WHITE.a(0.13)) }
fn more() -> Div { div().relative().flex_1().flex().justify_end().child(icon("MenuRight", theme::WHITE.a(0.9)).size(u(12.)).ml(u(10.)).mr(u(8.))) }
fn row(id: impl Into<ElementId>, sign: &str, color: Color, text: &'static str, behind: Option<Canvas<()>>) -> Stateful<Div> {
    let sign = if sign.is_empty() { picture("moongourd.png").size(u(15.)).into_any_element() } else { icon(sign, color.a(0.9)).size(u(15.)).into_any_element() };
    div().id(id).relative().overflow_hidden().row().flex_none().h(u(30.)).cursor_pointer().whitespace_nowrap().text_size(u(14.))
        .hover(|s| s.bg(theme::WHITE.a(0.07))).active(|s| s.bg(theme::WHITE.a(0.13))).on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .children(behind.map(|behind| behind.cover())).child(div().relative().ml(u(21.)).mr(u(6.)).flex_none().child(sign)).child(div().relative().mr(u(10.)).child(text))
}

#[cfg(test)]
mod tests {
    use super::{menu_place, runs_place, Rect};
    const SCREEN: Rect = Rect { x: 0, y: 0, w: 1920, h: 1080 };
    #[test]
    fn the_menu_stays_next_to_the_mouse_and_on_the_screen() {
        let menu = Rect { x: 0, y: 0, w: 200, h: 300 };
        assert_eq!(menu_place((100, 100), menu, SCREEN), Rect { x: 120, y: 100, ..menu });
        assert_eq!(menu_place((100, 900), menu, SCREEN), Rect { x: 120, y: 600, ..menu });
        assert_eq!(menu_place((1900, 500), menu, SCREEN), Rect { x: 1720, y: 500, ..menu });
    }
    #[test]
    fn the_runs_go_where_there_is_room() {
        let runs = Rect { x: 0, y: 0, w: 450, h: 200 };
        let menu = |x| Rect { x, y: 100, w: 200, h: 300 };
        assert_eq!(runs_place(menu(100), runs, SCREEN, 1.), Rect { x: 290, y: 110, ..runs });
        assert_eq!(runs_place(menu(1700), runs, SCREEN, 1.), Rect { x: 1260, y: 110, ..runs });
    }
}
