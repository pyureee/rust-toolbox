//! Today's events by the server's clock (`TimelineControl`, `EventControl`, `TimeMarkerControl`).
use super::{pieces::*, View};
use crate::{dialog::Sheet, theme::{self, Color}, ui::*};
use gpui::{prelude::*, *};
use toolbox_tcc::{dashboard::events, game::daily, Tcc};

/// 24 hours are this wide.
const DAY: f32 = 1100.;
const HOURS: Color = Color::argb(0x33AA_AAAA);

fn note(text: String) -> AnyElement { tip_box().px(px(8.)).py(px(4.)).text_color(pale(12)).child(text).into_any_element() }
fn color(text: &str) -> Color { u32::from_str_radix(text.trim_start_matches('#'), 16).map_or(Color::rgb(0x30AFFF), |c| Color::rgb(c & 0xFF_FFFF)) }

impl View {
    pub(super) fn timeline(&mut self, t: &Tcc, cx: &mut Context<Sheet<Self>>) -> AnyElement {
        let now = daily::server_time(t);
        let at = events::day_factor(now);
        let hours = (0..24).map(|hour| div().absolute().top_0().bottom_0().left(u(DAY / 24. * hour as f32)).w(u(DAY / 24.)).border_l_1().border_color(HOURS).when(hour == 23, |s| s.border_r_1())
            .child(div().absolute().left(u(-14.)).w(u(28.)).bottom(u(-17.)).text_center().text_size(u(11.)).text_color(Color::argb(0x99AA_AAAA)).child(format!("{hour}:00"))));
        let groups = t.dashboard.event_groups.iter().enumerate().map(|(row, group)| {
            let about = group.tooltip.clone();
            div().id(("group", row)).relative().flex_none().w(u(DAY)).h(u(16.))
                .child(div().id("line").absolute().top(u(5.)).left_0().right_0().h(u(6.)).bg(Color::argb(0x44AA_AAAA)).tip_bare(move |_| note(about.clone())))
                .children(group.events.iter().enumerate().map(|(place, event)| {
                    let (about, spot) = (event.tooltip(), (row, place));
                    // `EventControl` is a little wider than its time, and grows a little under the mouse.
                    let (width, grow) = ((DAY * event.length_factor()).max(14.), if self.event == Some(spot) { 1. } else { 0. });
                    div().id(("event", place)).absolute().top(u(1. - grow / 2.)).left(u(DAY * event.start_factor() - if width <= 14. { 7. } else { 0. } - grow)).w(u(width + 2. * grow)).h(u(14. + grow))
                        .rounded(u(5.)).border(ua(2.)).border_color(theme::WHITE).bg(color(&event.color)).opacity(0.9)
                        .on_hover(cx.listener(move |this, inside: &bool, _, cx| {
                            if *inside { this.dialog.event = Some(spot); } else if this.dialog.event == Some(spot) { this.dialog.event = None; }
                            cx.notify();
                        })).child(div().id("about").cover().tip_bare(move |_| note(about.clone())))
                }))
        });
        let specials = t.dashboard.special_events.iter().enumerate().map(|(at, event)| {
            let about = event.tooltip();
            div().id(("special", at)).absolute().top_0().bottom_0().left(u(DAY * event.start_factor() - 3.)).w(u(6.)).rounded(u(2.)).bg(theme::HP).tip_bare(move |_| note(about.clone()))
        });
        let name = events::marker_name(t);
        let marker = div().id("now").absolute().top(u(-26.)).bottom_0().left(u(DAY * at)).tip_bare(move |_| note(name.clone()))
            .child(div().absolute().top_0().bottom_0().left(u(-1.)).w(u(2.)).bg(theme::WHITE))
            // The label stays inside the window at both ends of the day.
            .child(div().absolute().top_0().left(u(-46. * at)).w(u(46.)).py(u(1.)).rounded(u(3.)).border_1().border_color(Color::rgb(0xAAAAAA)).bg(Color::rgb(0x555555))
                .text_center().text_size(u(15.)).line_height(u(18.)).text_color(Color::rgb(0xCCCCCC)).child(now.format("%H:%M").to_string()));
        panel().flex_1().min_h_0().mt(u(4.)).mb(u(30.)).pt(u(36.)).pb(u(25.)).flex().justify_center()
            .child(div().relative().w(u(DAY)).h_full().children(hours).child(div().relative().pt(u(18.)).col().children(groups)).children(specials).child(marker))
            .into_any_element()
    }
}
