//! The LFG list (`LfgListWindow`, and `ListingDt`, `TempListingDt`, `PlayerDt`, `ApplicantDt` of `DataTemplates`).
use crate::{anim::Glide, dialog::*, draw::{self, paint_line, paint_polygon, rhomb}, hub, native, text_field::{TextEvent, TextField}, theme::{self, gradient, Color}, ui::*};
use gpui::{prelude::*, *};
use std::{collections::HashMap, f32::consts::SQRT_2, time::Instant};
use toolbox_tcc::{actions::UiAction, game::User, lfg::{self, Listing, Sort}, player_menu, settings::LfgWindow, Tcc, WindowId};

type Key = (u32, bool);
const FAINT: Color = Color::argb(0xAAFF_FFFF);
const DEFAULT_TEXT: Color = Color::argb(0xCCFF_FFFF);
const SLATE: Color = Color::rgb(0x70_8090);
/// One line of the players in an open listing.
const PLAYER: f32 = 24.;

/// The settings with a text box in the "more actions" menu.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Number { Cooldown, MinLevel, MaxLevel }
const NUMBERS: [Number; 3] = [Number::Cooldown, Number::MinLevel, Number::MaxLevel];
impl Number {
    fn get(self, s: &LfgWindow) -> i32 { match self { Self::Cooldown => s.auto_publicize_cooldown, Self::MinLevel => s.min_level, Self::MaxLevel => s.max_level } }
    fn set(self, s: &mut LfgWindow, value: i32) {
        match self { Self::Cooldown => s.set_auto_publicize(value), Self::MinLevel => s.set_min_level(value), Self::MaxLevel => s.set_max_level(value) }
    }
}
pub struct View {
    list: ScrollHandle,
    /// The player's own message, and the listing it belongs to.
    message: Entity<TextField>,
    editing: Option<Key>,
    numbers: [Entity<TextField>; 3],
    menu: bool,
    /// How far each listing is folded out.
    unfolded: HashMap<Key, Glide>,
    born: Instant,
}
impl Dialog for View {
    const TITLE: &'static str = "LFG";
    const FOCUS: bool = false;
    fn new(_: WindowId, window: &mut Window, cx: &mut Context<Sheet<Self>>) -> Self {
        let message = cx.new(|cx| TextField::new("", cx));
        cx.subscribe_in(&message, window, |sheet, _, event, window, cx| {
            let Some(key) = sheet.dialog.editing else { return };
            match event {
                TextEvent::Changed(text) => hub::with(cx, |t| if t.lfg.listings.iter().any(|l| l.key() == key && l.message != *text) { lfg::set_message(t, key, text) }),
                TextEvent::Submit => { hub::with(cx, |t| lfg::post(t, key)); window.blur(cx); }
                TextEvent::Cancel => window.blur(cx),
            }
        }).detach();
        let numbers = NUMBERS.map(|number| {
            let field = cx.new(|cx| TextField::new("", cx));
            cx.subscribe_in(&field, window, move |_, _, event, window, cx| if !matches!(event, TextEvent::Changed(_)) { window.blur(cx); }).detach();
            let (focus, typed) = (field.read(cx).focus.clone(), field.clone());
            cx.on_blur(&focus, window, move |_, _, cx| {
                let value = typed.read(cx).text.trim().parse().ok();
                hub::with(cx, |t| if let Some(value) = value.filter(|v| *v != number.get(&t.settings.lfg_window_settings)) { t.edit_settings(|s| number.set(&mut s.lfg_window_settings, value)); });
                cx.notify();
            }).detach();
            field
        });
        for field in numbers.iter().chain([&message]) {
            let focus = field.read(cx).focus.clone();
            cx.on_blur(&focus, window, |sheet, window, cx| sheet.dialog.release_keyboard(window, cx)).detach();
        }
        Self { list: ScrollHandle::new(), message, editing: None, numbers, menu: false, unfolded: HashMap::new(), born: Instant::now() }
    }
    fn shown(&mut self, _: &mut Window, cx: &mut Context<Sheet<Self>>) { hub::with(cx, |t| lfg::set_visible(t, true)); }
    fn closed(&mut self, cx: &mut Context<Sheet<Self>>) { self.menu = false; hub::with(cx, |t| lfg::set_visible(t, false)); }
    fn animating(&self, t: &Tcc) -> Option<u64> {
        if !t.lfg.visible { return None; }
        if self.unfolded.values().any(Glide::running) { return Some(16); }
        if t.lfg.listings.iter().any(|l| !l.can_apply && !l.is_my_lfg) { return Some(33); }
        lfg::is_auto_publicizing(t).then_some(66)
    }
    fn render(&mut self, t: &mut Tcc, window: &mut Window, cx: &mut Context<Sheet<Self>>) -> AnyElement {
        self.follow(t, window, cx);
        let back = |margin: (f32, f32, f32, f32), color: Color| div().absolute().left(u(margin.0)).top(u(margin.1)).right(u(margin.2)).bottom(u(margin.3)).rounded(u(5.)).bg(color)
            .border_1().border_color(theme::REVAMP_BORDER).opacity(0.95).drop_shadow();
        let rows: Vec<_> = lfg::sorted(t).into_iter().map(|l| if l.temp { self.draft(l, cx).into_any_element() } else { self.listing(t, l, cx).into_any_element() }).collect();
        div().w(u(622.)).h(u(500.)).p(u(11.)).child(div().relative().size_full().col()
            .on_mouse_down(MouseButton::Left, |_, window, cx| window.blur(cx))
            .child(back((0., 0., 0., 0.), theme::REVAMP_BACKGROUND)).child(back((10., 71., 10., 10.), theme::REVAMP_DARKER_BACKGROUND))
            .child(self.title(t, cx)).child(header())
            .child(scroll("list", &self.list, div().col().children(rows)).mt(u(6.)).mx(u(12.)).h(u(390.)))
            .child(rhomb_sign(40., (theme::TCC_NORMAL_GRADIENT0, theme::TCC_NORMAL_GRADIENT1), theme::REVAMP_BACKGROUND, "Users").absolute().left(u(20. - 20. * SQRT_2)).top(u(22. - 20. * SQRT_2))))
            .into_any_element()
    }
    fn scene(t: &mut Tcc, name: &str) { scene::fill(t, name); }
}
impl View {
    /// Bring the text boxes and the folding up to date with the list.
    fn follow(&mut self, t: &Tcc, window: &Window, cx: &mut Context<Sheet<Self>>) {
        if let Some(mine) = t.lfg.listings.iter().find(|l| l.is_my_lfg) {
            let new = self.editing.replace(mine.key()) != Some(mine.key());
            let field = self.message.read(cx);
            if field.text != mine.message && (new || !field.focus.is_focused(window)) { self.message.update(cx, |field, cx| field.set_text(mine.message.clone(), cx)); }
        } else { self.editing = None; }
        for (number, field) in NUMBERS.into_iter().zip(&self.numbers) {
            let value = number.get(&t.settings.lfg_window_settings).to_string();
            let shown = field.read(cx);
            if shown.text != value && !shown.focus.is_focused(window) { field.update(cx, |field, cx| field.set_text(value, cx)); }
        }
        self.unfolded.retain(|key, _| t.lfg.listings.iter().any(|l| l.key() == *key));
        for l in &t.lfg.listings { self.unfolded.entry(l.key()).or_insert_with(|| Glide::at(f32::from(l.is_expanded))).go(f32::from(l.is_expanded), 150); }
    }
    /// The window leaves the keyboard to the game, except while one of its text boxes is in use (`UndoUnfocusable`).
    fn take_keyboard(&self, focus: &FocusHandle, window: &mut Window, cx: &mut App) {
        window.focus(focus, cx);
        let Some(native) = native::handle(window).filter(|_| !hub::is_fixture(cx)) else { return };
        cx.defer(move |_| { native.style(native::Style { topmost: true, no_focus: false, click_through: false }); native::focus(native); });
    }
    fn release_keyboard(&self, window: &mut Window, cx: &mut App) {
        // Also when another window came in front, or this one would keep taking the keyboard.
        if !window.is_window_active() { window.blur(cx); }
        if self.numbers.iter().chain([&self.message]).any(|field| field.read(cx).focus.is_focused(window)) { return; }
        let Some(native) = native::handle(window).filter(|_| !hub::is_fixture(cx)) else { return };
        cx.defer(move |_| native.style(native::Style { topmost: true, no_focus: true, click_through: false }));
    }
    /// A text box that asks for the keyboard when it is clicked.
    fn text_box(&self, field: &Entity<TextField>, cx: &mut Context<Sheet<Self>>) -> Div {
        let focus = field.read(cx).focus.clone();
        div().flex().items_center().capture_any_mouse_down(cx.listener(move |sheet, event: &MouseDownEvent, window, cx| if event.button == MouseButton::Left { sheet.dialog.take_keyboard(&focus, window, cx); }))
            .child(field.clone())
    }
    /// `CreateMessageCommand`: a new message, ready to be typed.
    fn create(&mut self, window: &mut Window, cx: &mut Context<Sheet<Self>>) {
        let started = hub::with(cx, |t| { let can = lfg::can_create(t); lfg::create(t); can });
        if started { let focus = self.message.read(cx).focus.clone(); self.take_keyboard(&focus, window, cx); }
        self.list.set_offset(point(px(0.), px(0.)));
    }

    // ---- title and menu
    fn title(&self, t: &Tcc, cx: &mut Context<Sheet<Self>>) -> Div {
        let count = |text: String, color: u32| div().text_size(u(20.)).font_weight(FontWeight::NORMAL).text_color(Color::argb(color)).child(text);
        let line = || div().flex_none().w(px(1.)).h(u(34.)).bg(theme::WHITE.a(0.07));
        let button = |id: &'static str, name: &'static str, on: bool| div().id(id).flex_none().center().w(u(40.)).h_full().cursor_pointer().opacity(if on { 0.5 } else { 0.15 })
            .when(on, |s| s.hover(|s| s.opacity(1.))).on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()).child(icon(name, theme::WHITE).size(u(16.)));
        let (running, stays) = (lfg::is_auto_publicizing(t), t.lfg.auto_publicize);
        let turn = (self.born.elapsed().as_secs_f32() / 2.).fract() * std::f32::consts::TAU;
        div().relative().row().flex_none().h(u(50.)).pl(u(55.))
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| { window.blur(cx); this.start_drag(); }))
            .child(div().flex_1().flex().items_baseline().mb(u(8.)).opacity(0.8).text_size(u(24.)).font_weight(FontWeight::THIN).text_color(Color::rgb(0xEEEEEE)).child("Looking for group\u{a0}")
                .child(count(t.lfg.listings.len().to_string(), 0x55FF_FFFF)).child(count("/".into(), 0x33FF_FFFF)).child(count(t.lfg.total.to_string(), 0x33FF_FFFF)))
            .when(running, |s| s.child(div().id("auto").flex_none().center().w(u(40.)).h_full().cursor_pointer().hover(|s| s.bg(theme::WHITE.a(0.04)))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()).on_click(act(lfg::toggle_auto_publicize))
                .tip(if stays { "Auto-publicize running. Click to disable." } else { "Disabling after cooldown ends. Click to keep enabled." })
                .child(icon("Auto", theme::WHITE.a(if stays { 1. } else { 0.3 })).size(u(16.)).with_transformation(Transformation::rotate(radians(turn))))))
            .child(button("create", "Add", lfg::can_create(t)).tip("Create new LFG message.").on_click(cx.listener(|this, _, window, cx| this.dialog.create(window, cx))))
            .child(button("reload", "Reload", true).tip("Refresh LFG list (same as pressing LFG hotkey)").on_click(act(lfg::reload)))
            .child(line())
            .child(div().relative().h_full().child(button("actions", "DotsVertical", true).tip("More actions...")
                    .on_click(cx.listener(|this, _, _, cx| { this.dialog.menu = true; cx.notify(); })))
                .when(self.menu, |s| s.child(self.actions(t, cx))))
            .child(line())
            .child(button("close", "Close", true).on_click(cx.listener(|this, _, _, cx| this.close(cx))))
    }
    fn close_menu(&mut self, cx: &mut Context<Sheet<Self>>) { if std::mem::take(&mut self.menu) { cx.notify(); } }
    fn actions(&self, t: &Tcc, cx: &mut Context<Sheet<Self>>) -> impl IntoElement {
        let (running, hidden) = (lfg::is_auto_publicizing(t), t.settings.lfg_window_settings.hide_trade_listings);
        let line = || div().mx(u(10.)).h(px(1.)).bg(theme::WHITE.a(0.07));
        let tick = |id: &'static str, on: bool, change: fn(&mut Tcc)| check_box(id, on, 16., move |_, _, cx| hub::with(cx, change)).mr(u(10.));
        let hide: fn(&mut Tcc) = |t| t.edit_settings(|s| s.lfg_window_settings.hide_trade_listings ^= true);
        let number = |index: usize, label: &'static str, on: bool, cx: &mut Context<Sheet<Self>>| {
            let value = self.numbers[index].read(cx).text.clone();
            let field = if on { self.text_box(&self.numbers[index], cx) } else { div().row().child(value) };
            div().row().h(u(36.)).pl(u(8.)).pr(u(10.)).when(!on, |s| s.opacity(0.4)).child(field.w(u(20.)).h(u(22.)).mr(u(8.)).border_b_1().border_color(theme::WHITE.a(0.67))).child(label)
        };
        let menu = menu_card("menu").on_hover(cx.listener(|this, inside: &bool, window, cx| {
                // Someone who types a number may move the mouse away.
                if !*inside && !this.dialog.numbers.iter().any(|field| field.read(cx).focus.is_focused(window)) { this.dialog.close_menu(cx); }
            }))
            .on_mouse_down_out(cx.listener(|this, _, _, cx| this.dialog.close_menu(cx)))
            .child(menu_item("collapse", sign("CollapseAll"), "Collapse all").tip("Collapse any expanded LFG").on_click(act(lfg::collapse_all)))
            .child(menu_item("publicize", tick("publicize-on", running, lfg::toggle_auto_publicize), "Auto publicize").on_click(act(lfg::toggle_auto_publicize))
                .tip("Enable auto-publicize of LFG message with a configurable cooldown."))
            .child(number(0, "cooldown (sec)", !running, cx).pl(u(18.))).child(line())
            .child(number(1, "Min level", true, cx)).child(number(2, "Max level", true, cx)).child(line())
            .child(menu_item("trades", tick("trades-on", hidden, hide), "Hide trade listings").on_click(act(hide)))
            .child(menu_item("filter", sign("Settings"), "Configure filter").on_click(act(|t| t.ui(UiAction::Show(WindowId::LfgFilterConfig)))));
        div().absolute().top_0().left_0().child(deferred(anchored().snap_to_window_with_margin(px(4.)).child(menu)).with_priority(10))
    }

    // ---- the list
    /// The player's message before it is posted (`TempListingDt`).
    fn draft(&self, l: &Listing, cx: &mut Context<Sheet<Self>>) -> impl IntoElement {
        let key = l.key();
        let button = |id: &'static str, name: &'static str| div().id(id).flex_none().center().w(u(21.)).h(u(17.)).ml(u(5.)).mt(u(2.)).cursor_pointer().opacity(0.5).hover(|s| s.opacity(1.))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()).child(icon(name, theme::WHITE).size(u(11.))).tip("Apply");
        let raid = l.is_raid;
        row_card().h(u(28.)).row().pl(u(5.)).pr(u(5.)).border_l_2().border_color(theme::GREEN).bg(theme::REVAMP_BACKGROUND)
            .child(div().cover().bg(gradient(92., theme::GREEN.a(0.5), theme::GREEN.a(0.))))
            .child(self.text_box(&self.message, cx).relative().w(u(310.)).ml(u(5.)).text_size(u(14.)).text_color(theme::WHITE.a(0.6)))
            .child(div().id("raid").relative().row().h_full().px(u(7.)).cursor_pointer().text_color(theme::GREEN).hover(|s| s.bg(theme::WHITE.a(0.06)))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()).on_click(act(move |t| lfg::set_raid(t, key, !raid)))
                .child(div().ml(u(5.)).mr(u(12.)).opacity(0.9).child("Raid"))
                .child(div().center().size(u(14.)).rounded(u(3.)).border_1().border_color(theme::GREEN).when(raid, |s| s.child(icon("Confirm", theme::GREEN).size(u(10.))))))
            .child(div().flex_1())
            .child(button("post", "Confirm").relative().on_click(act(move |t| lfg::post(t, key)))).child(button("drop", "Close").relative().on_click(act(move |t| lfg::remove(t, key))))
    }
    /// `ListingDt`.
    fn listing(&self, t: &Tcc, l: &Listing, cx: &mut Context<Sheet<Self>>) -> impl IntoElement {
        let (key, id) = (l.key(), l.leader_id as usize);
        let (twitch, trade, mine) = (l.is_twitch(), l.is_trade(), l.is_my_lfg);
        let kind = if twitch { theme::TWITCH } else if trade { theme::CHAT_TRADE } else if l.is_raid { theme::TIER4_DUNGEON } else { theme::CHAT_PARTY };
        let (bar, hover) = if l.is_full_offline { (SLATE, SLATE) } else { (kind, if mine { theme::GREEN.a(0.5) } else { kind.a(0.5) }) };
        let text = if mine { theme::GREEN } else if twitch || trade { kind } else { FAINT };
        let message = if mine && self.editing == Some(key) {
            self.text_box(&self.message, cx)
        } else if twitch {
            div().cursor_pointer().on_mouse_down(MouseButton::Left, press(move |t| lfg::browse_twitch(t, key))).child(div().truncate().child(l.message.clone()))
        } else { div().truncate().child(l.message.clone()) };
        let leader = l.leader_name.clone();
        let dots = l.players.iter().map(|p| div().flex_none().m(u(1.)).size(u(3.)).rounded_full().opacity(0.5).bg(theme::role(p.role())));
        let left = (l.apply_at - t.now).max(0) as f32 / lfg::APPLY_COOLDOWN_MS as f32;
        let unfolded = self.unfolded.get(&key).map_or(1., Glide::value);
        let head = div().id(("listing", id)).group("listing").relative().row().min_h(u(27.)).px(u(5.))
            .on_mouse_down(MouseButton::Left, move |_, window, cx| { cx.stop_propagation(); window.blur(cx); hub::with(cx, |t| lfg::toggle(t, key)); })
            .child(div().absolute().top_0().bottom_0().left_0().right(u(27.)).opacity(0.3).invisible().group_hover("listing", |s| s.visible()).bg(hover))
            .child(div().relative().w(u(345.)).flex_none().row()
                .child(div().flex_1().min_w_0().pl(u(5.)).text_size(u(14.)).text_color(text).child(message))
                .child(div().flex_none().mx(u(15.)).text_size(u(10.)).text_color(theme::WHITE.a(0.33)).child(age(t.now - l.created))))
            .child(div().relative().flex_1().min_w_0().row()
                .child(div().id(("leader", id)).max_w(u(100.)).truncate().text_color(if twitch || trade { kind } else { DEFAULT_TEXT }).child(leader.clone()).tip(leader)))
            .child(div().relative().flex_none().w(u(50.)).mt(px(1.)).flex().flex_row_reverse().flex_wrap().children(dots))
            .child(div().relative().flex_none().w(u(20.)).text_right().text_color(DEFAULT_TEXT).child(l.player_count.to_string()))
            .child(div().relative().flex_none().w(u(22.)).h(u(22.)).center()
                .when(left > 0. && !mine, |s| s.child(draw::arc(0., 359.9 * left, 10., theme::TIER5_DUNGEON.a(0.8)).cover().left(u(4.)).right(u(-4.))))
                .child(div().id(("menu", id)).relative().ml(u(7.)).center().w(u(15.)).h(u(20.)).cursor_pointer().opacity(0.5).hover(|s| s.opacity(1.)).tip("Apply")
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()).on_click(act(move |t| lfg::set_menu(t, key, true)))
                    .child(icon("DotsVertical", theme::WHITE).size(u(12.)))
                    .when(l.is_popup_open, |s| s.child(listing_menu(l)))));
        let leads = lfg::am_i_leader(t);
        row_card().bg(theme::REVAMP_BACKGROUND).when(l.is_full_offline, |s| s.opacity(0.5)).child(div().cover().bg(theme::BLACK.a(0.13)))
            .child(head)
            .when(unfolded > 0. && !l.players.is_empty(), |s| s.child(div().relative().overflow_hidden().bg(theme::BLACK.a(0.13)).border_t_1().border_color(theme::WHITE.a(0.04))
                .child(folding(l.players.len(), unfolded).mt(u(5. * unfolded)).mb(u(3. * unfolded)).mx(u(10.)).children(l.players.iter().map(|p| person(p, "player", theme::WHITE.a(0.4)))))
                .when(mine && !l.applicants.is_empty(), |s| s
                    .child(div().flex().h(px(1.)).child(div().flex_1().bg(gradient(90., theme::WHITE.a(0.), theme::WHITE.a(0.2)))).child(div().flex_1().bg(gradient(90., theme::WHITE.a(0.2), theme::WHITE.a(0.)))))
                    .child(folding(l.applicants.len(), unfolded).mt(u(4. * unfolded)).mb(u(3. * unfolded)).mx(u(10.)).children(l.applicants.iter().map(|p| applicant(p, leads)))))))
            .child(div().absolute().left_0().top_0().bottom_0().w(u(3.)).rounded_l(px(1.)).opacity(0.5).bg(bar))
    }
}
/// The heads of the columns; a click sorts by them.
fn header() -> Div {
    let head = |id: &'static str, text: &'static str, sort: Sort| div().id(id).flex_none().row().px(u(5.)).py(u(3.)).cursor_pointer().text_color(Color::argb(0xFFAAAAAA)).hover(|s| s.bg(theme::WHITE.a(0.04))).active(|s| s.bg(theme::WHITE.a(0.12)))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()).on_click(act(move |t| lfg::sort_by(t, sort))).child(text);
    div().relative().flex().flex_none().h(u(22.)).ml(u(10.)).mr(u(15.))
        .child(head("by-message", "Message", Sort::Message).ml(u(5.)).w(u(275.))).child(head("by-time", "Time", Sort::Time).w(u(70.)).justify_end())
        .child(head("by-leader", "Leader", Sort::Leader).flex_1()).child(head("by-count", "Count", Sort::Count).px(u(16.)).mr(u(19.)))
}
fn row_card() -> Div { div().relative().flex_none().col().m(px(1.)).rounded(px(1.)).overflow_hidden() }
/// `DurationToStringConverter` in its extended form.
fn age(ms: i64) -> String {
    let minutes = ms.max(0) / 60_000;
    match (minutes / 1440, minutes / 60 % 24, minutes % 60) { (0, 0, m) => format!("{m}m"), (0, h, m) => format!("{h}h {m}m"), (d, h, m) => format!("{d}d {h}h {m}m") }
}
/// Lines that fold out from above.
fn folding(lines: usize, part: f32) -> Div { div().col().overflow_hidden().h(u(lines as f32 * PLAYER * part)) }
/// `PlayerDt`: class, level, name and place. A right click opens the player's menu.
fn person(p: &User, id: &'static str, name: Color) -> Stateful<Div> {
    let (who, server, level, class) = (p.name.clone(), p.server_id, p.level as i32, p.class);
    let small = |text: String| div().text_size(u(10.)).text_color(Color::argb(0x5599_9999)).child(text);
    div().id((id, p.player_id as usize)).flex_none().row().h(u(PLAYER)).when(!p.online, |s| s.opacity(0.3)).hover(|s| s.bg(gradient(90., Color::argb(0x22DD_DDFF), Color::argb(0x00DD_DDFF))))
        .on_mouse_down(MouseButton::Left, |_, window, cx| { cx.stop_propagation(); window.blur(cx); })
        .on_mouse_down(MouseButton::Right, press(move |t| player_menu::open(t, &who, server, level, class)))
        .child(div().flex_none().w(relative(1. / 3.)).row().overflow_hidden().child(icon(p.class.svg(), FAINT).m(u(4.)).size(u(16.)))
            .child(small(format!("lv.\u{a0}{}\u{a0}", p.level))).child(div().truncate().text_color(name).child(p.name.clone()))
            .when(p.is_leader, |s| s.child(icon("DelegateLeader", theme::GOLD).size(u(8.)).mx(u(5.)))))
        .child(div().flex_1().min_w_0().truncate().text_color(theme::WHITE.a(0.4)).child(p.location.clone()))
}
/// `ApplicantDt`: the same with buttons.
fn applicant(p: &User, leads: bool) -> impl IntoElement {
    let (id, server, index) = (p.player_id, p.server_id, p.player_id as usize);
    let name = || p.name.clone();
    let (inspected, accepted) = (name(), name());
    person(p, "applicant", theme::GOLD)
        .child(icon_button(("inspect", index), "Eye", 18., theme::WHITE.a(0.73)).tip("Inspect").on_click(act(move |t| lfg::inspect(t, &inspected, server))))
        .when(leads, |s| s.child(icon_button(("accept", index), "Confirm", 18., theme::GREEN).tip("Accept").on_click(act(move |t| lfg::accept(t, &accepted))))
            .child(icon_button(("decline", index), "Close", 18., theme::HP).tip("Decline").on_click(act(move |t| lfg::decline(t, id, server)))))
}
fn sign(name: &str) -> Svg { icon(name, theme::WHITE).size(u(16.)).mr(u(10.)) }
fn menu_card(id: impl Into<ElementId>) -> Stateful<Div> {
    div().id(id).occlude().col().rounded(u(5.)).border_1().border_color(theme::REVAMP_BORDER).bg(theme::REVAMP_DARKER_BACKGROUND).opacity(0.95).glow(theme::BLACK.a(0.4), 15.)
        .text_size(u(12.)).font_weight(FontWeight::NORMAL).text_color(theme::WHITE).on_mouse_down(MouseButton::Left, |_, window, cx| { cx.stop_propagation(); window.blur(cx); })
}
fn menu_item(id: &'static str, sign: impl IntoElement, text: impl Into<SharedString>) -> Stateful<Div> {
    div().id(id).row().flex_none().h(u(36.)).px(u(10.)).rounded(u(3.)).cursor_pointer().whitespace_nowrap().hover(|s| s.bg(theme::WHITE.a(0.05))).active(|s| s.bg(theme::WHITE.a(0.15)))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()).child(sign).child(text.into())
}
/// What can be done with one listing.
fn listing_menu(l: &Listing) -> impl IntoElement {
    let (key, leader) = (l.key(), l.leader_name.clone());
    let close = move |cx: &mut App| hub::with(cx, |t| lfg::set_menu(t, key, false));
    let menu = menu_card("menu").on_hover(move |inside, _, cx| if !*inside { close(cx) }).on_mouse_down_out(move |_, _, cx| close(cx)).map(|menu| if l.is_my_lfg {
        menu.child(menu_item("remove", sign("Close"), "Remove").on_click(act(move |t| lfg::remove(t, key))))
            .child(menu_item("applies", sign("Reload"), "Refresh applies").on_click(act(lfg::refresh_applicants)))
    } else {
        menu.child(menu_item("apply", sign("UserAdd"), "Apply").when(!l.can_apply, |s| s.opacity(0.3)).on_click(act(move |t| lfg::apply(t, key))))
            .child(menu_item("whisper", sign("ChatMessage"), format!("Whisper {leader}")).on_click(act(move |t| lfg::whisper(t, &leader))))
    });
    div().absolute().top_0().right_0().child(deferred(anchored().anchor(Anchor::TopRight).snap_to_window_with_margin(px(4.)).child(menu)).with_priority(10))
}
/// A picture on a square that stands on its corner, `side` long and as wide as its diagonal.
pub(super) fn rhomb_sign(side: f32, (from, to): (Color, Color), background: Color, name: &str) -> Div {
    let shape = draw::shape(move |bounds, window| {
        let unit = unit(window);
        paint_polygon(window, &rhomb(bounds, 0.), background);
        paint_polygon(window, &rhomb(bounds, 5. * SQRT_2 * unit), theme::WHITE.a(0.13));
        paint_polygon(window, &rhomb(bounds, 0.), gradient(180., from.a(0.2), to.a(0.2)));
        paint_line(window, &rhomb(bounds, 0.7 * unit), unit, true, gradient(180., from, to));
    });
    div().relative().size(u(side * SQRT_2)).center().child(shape.cover()).child(icon(name, theme::WHITE).size(u(30.)))
}

mod scene {
    use toolbox_tcc::{game::User, lfg::{self, Listing}, Class, Tcc};
    fn user(id: u32, name: &str, class: Class, leader: bool) -> User {
        User { player_id: id, name: name.into(), class, level: 70, is_leader: leader, online: id % 5 != 4, location: "Velika".into(), ..User::default() }
    }
    pub fn fill(t: &mut Tcc, name: &str) {
        (t.game.me.player_id, t.game.me.name, t.lfg.visible, t.lfg.total) = (1, "Foglio".into(), true, 9);
        let classes = [Class::Warrior, Class::Priest, Class::Archer, Class::Brawler, Class::Mystic];
        let listing = |id: u32, leader: &str, message: &str, players: usize, minutes: i64| Listing {
            leader_id: id, leader_name: leader.into(), message: message.into(), player_count: players as i32, created: t.now - minutes * 60_000,
            players: (0..players).map(|i| user(id + i as u32, &if i == 0 { leader.to_owned() } else { format!("Player.{i}") }, classes[i % 5], i == 0)).collect(), ..Listing::default()
        };
        t.lfg.listings = vec![
            Listing { is_expanded: name != "own", ..listing(100, "Killian", "AANM 3 dps, link achievement", 5, 4) }, Listing { is_raid: true, ..listing(200, "Lakan", "RKNM raid <guild>", 17, 75) },
            Listing { can_apply: false, apply_at: t.now + 3400, ..listing(300, "Samael.with.a.long.name", "Looking for one healer, a message that is much too long to be shown", 3, 1) },
            listing(400, "Gula", "WTS dyad niveots", 1, 1500), listing(500, "Streamer", "twitch.tv/foglio live", 1, 12), Listing { is_full_offline: true, ..listing(600, "Sleeper", "CSNM", 1, 200) },
        ];
        match name {
            "own" => {
                let mut mine = Listing { is_my_lfg: true, is_expanded: true, ..listing(1, "Foglio", "RMHM fast run", 3, 2) };
                mine.applicants = vec![user(50, "Applicant", Class::Ninja, false), user(51, "Healer", Class::Priest, false)];
                t.lfg.listings.push(mine);
                (t.game.connected, t.game.logged, t.game.loading_screen) = (true, true, false);
                lfg::toggle_auto_publicize(t);
            }
            "draft" => lfg::create(t),
            "menu" => t.lfg.listings[1].is_popup_open = true,
            _ => {}
        }
    }
}
#[cfg(test)]
mod tests {
    #[test]
    fn ages_name_every_unit_up_to_the_largest() {
        let minutes = |m: i64| super::age(m * 60_000);
        assert_eq!((minutes(0), minutes(59), minutes(61), minutes(1500)), ("0m".into(), "59m".into(), "1h 1m".into(), "1d 1h 0m".into()));
    }
}
