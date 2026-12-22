//! The stack of notifications (`NotificationAreaWindow`, `DefaultNotificationControl`, `ProgressNotificationControl`).
use crate::{frame::*, theme, ui::*};
use chrono::{Local, TimeZone};
use gpui::{prelude::*, *};
use std::{cell::Cell, collections::HashMap, rc::Rc};
use toolbox_tcc::{notifications::{self, Notification, SLIDE_MS}, settings::VERSION, NotificationTemplate, NotificationType, Tcc, WindowId};

pub struct View {
    /// How high each notification came out (in screen pixels), for shrinking it away.
    heights: HashMap<i32, Rc<Cell<f32>>>,
}
impl Widget for View {
    const TITLE: &'static str = "Notification area";
    const BUTTONS: Buttons = Buttons { hide: false, auto_dim: false, ..Buttons::ALL };
    const GAPS: bool = true;
    fn new(_: WindowId, _: &mut Context<Frame<Self>>) -> Self { Self { heights: HashMap::new() } }
    fn render(&mut self, t: &mut Tcc, _: &mut Window, _: &mut Context<Frame<Self>>) -> AnyElement {
        let shown = &t.notifications.shown;
        self.heights.retain(|id, _| shown.iter().any(|n| n.id == *id));
        // The size is fixed, so the stack never makes the window jump.
        div().w(u(300.)).h(u(410.)).px(u(10.)).col().items_start()
            .children(shown.iter().map(|n| item(n, t.now, self.heights.entry(n.id).or_default().clone())))
            .into_any_element()
    }
    fn animating(&self, t: &Tcc) -> Option<u64> {
        let shown = &t.notifications.shown;
        if shown.iter().any(|n| n.moving(t.now)) { return Some(16); }
        // The bar loses at most 250 units while it runs out; faster steps would not be seen.
        shown.iter().filter_map(|n| n.ends.map(|ends| ((ends - n.runs_from) / 250).clamp(33, 100) as u64)).min()
    }
    fn scene(t: &mut Tcc, name: &str) {
        let start = t.now;
        t.notify("TCC", "Adventure coins maxed!", NotificationType::Info);
        t.notify("Vanguard", "Daily guild BAM will spawn soon!", NotificationType::Success);
        t.notify("TCC update manager", "A new version of the database is ready. It is used the next time a character logs in.", NotificationType::Warning);
        t.notify("TCC", "Failed to upload guild BAM info.", NotificationType::Error);
        let id = notifications::add(t, "TCC icon updater", "Updating 312 icons...", NotificationType::Info, -1, NotificationTemplate::Progress, -1);
        notifications::update(t, id, |n| n.progress = 60.);
        t.now = start + if name == "leaving" { 5480 } else { 2000 };
        if name == "leaving" { for n in &mut t.notifications.shown { n.leaving = (n.id < 2).then_some(start + 5250 - 160 * n.id as i64); } }
    }
}
/// `QuadraticEase`: fast first, then slower.
fn ease(part: f32) -> f32 { 1. - (1. - part) * (1. - part) }
fn item(n: &Notification, now: i64, height: Rc<Cell<f32>>) -> AnyElement {
    let part = |since: i64| ((now - since) as f32 / SLIDE_MS as f32).clamp(0., 1.);
    // In: up from 20 below. Out: up by 20 and gone, then the others close the gap.
    let (opacity, shift, room) = match n.leaving {
        None => { let come = part(n.appeared); (come, 20. * (1. - ease(come)), 1.) }
        Some(since) => { let go = part(since); (1. - go, -20. * ease(go), 1. - ease(part(since + SLIDE_MS))) }
    };
    let (id, measured) = (n.id, height.clone());
    let card = div().relative().top(u(shift)).opacity(opacity * 0.95).child(card(n, now))
        .child(canvas(move |bounds, _, _| measured.set(f32::from(bounds.size.height)), |_, _, _, _| {}).cover());
    if room < 1. { return div().flex_none().h(px((height.get() * room).max(0.))).overflow_hidden().into_any_element(); }
    div().id(("notification", id as usize)).flex_none().child(solid(card)).into_any_element()
}
fn card(n: &Notification, now: i64) -> Div {
    let color = theme::notification(n.kind);
    let line = |s: Div| s.text_size(u(10.)).text_color(theme::WHITE.a(0.2)).whitespace_nowrap();
    let layer = move |part: f32| div().absolute().top_0().bottom_0().left_0().w(relative(part)).rounded(u(4.)).bg(color).opacity(0.1);
    let time = Local.timestamp_millis_opt(n.created).single().map_or(String::new(), |time| time.format("%H:%M:%S").to_string());
    let id = n.id;
    // The bottom margin is inside, so that it shrinks away with the card.
    div().p(u(5.)).child(div().min_w(u(200.)).max_w(u(250.)).rounded(u(5.)).border_1().border_color(theme::REVAMP_BORDER.a(0.9)).bg(theme::REVAMP_BACKGROUND.a(0.9))
        .when(!n.moving(now), |s| s.drop_shadow())
        .child(div().relative().center().min_h(u(18.)).px(u(20.)).py(u(2.)).text_size(u(12.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::WHITE.a(0.27)).child(n.title.clone())
            .when(n.can_close, |s| s.child(div().absolute().right_0().top_0().bottom_0().center().child(
                div().id(("close", id as usize)).size(u(18.)).center().rounded(u(3.)).hover(|s| s.bg(theme::WHITE.a(0.1)))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()).on_click(act(move |t| notifications::close(t, id)))
                    .child(icon("Close", theme::WHITE).size(u(8.)))))))
        // A coloured edge of one pixel: the colour below and the card's own background on top of it.
        .child(div().rounded(u(5.)).bg(color).p(px(1.)).child(div().relative().rounded(u(4.)).bg(theme::REVAMP_BACKGROUND)
            .child(layer(1.))
            .when(n.template == NotificationTemplate::Progress, |s| s.child(layer((n.progress / 100.).clamp(0., 1.) as f32)))
            .child(layer(n.time_left(now) as f32))
            .child(div().relative().px(u(12.)).py(u(10.)).text_size(u(12.)).text_color(theme::WHITE).flex().justify_center().child(div().min_w_0().child(n.text.clone())))))
        .child(div().flex().justify_between().gap(u(20.)).px(u(10.)).pt(u(2.)).pb(u(4.)).child(line(div()).child(VERSION)).child(line(div()).child(time))))
}
