//! A player's last dungeon runs, next to the player menu (`MoongourdPopup`). The menu puts it in its place and closes it.
use super::player_menu::appear;
use crate::{dialog::*, hub, theme, ui::*};
use gpui::{prelude::*, *};
use std::time::Instant;
use toolbox_tcc::{interop::moongourd::{self, Encounter}, Tcc, WindowId};

pub struct View { since: Option<Instant> }
impl Dialog for View {
    const TITLE: &'static str = "Moongourd";
    const PLACEMENT: Placement = Placement::Mouse;
    const FOCUS: bool = false;
    fn new(_: WindowId, _: &mut Window, _: &mut Context<Sheet<Self>>) -> Self { Self { since: None } }
    fn shown(&mut self, _: &mut Window, cx: &mut Context<Sheet<Self>>) { self.since = (!hub::is_fixture(cx)).then(Instant::now); }
    fn animating(&self, _: &Tcc) -> Option<u64> { (appear(self.since) < 1.).then_some(16) }
    fn render(&mut self, t: &mut Tcc, _: &mut Window, _: &mut Context<Sheet<Self>>) -> AnyElement {
        let state = &t.interop.moongourd;
        let title = div().row().flex_none().child(picture("moongourd.png").m(u(5.)).size(u(20.)))
            .child(div().flex_1().flex().justify_center().mr(u(5.)).whitespace_nowrap().text_color(theme::WHITE.a(0.47))
                .child("Five most recent\u{a0}").child(div().text_color(theme::MOONGOURD_ACCENT).child(state.player.clone())).child("'s Moongourd parses"));
        let cell = |width: f32| div().flex_none().center().w(u(width)).p(u(3.));
        let heads = div().flex().px(u(6.)).border_t_2().border_color(theme::MOONGOURD_ACCENT).bg(theme::MOONGOURD_HEADER).text_color(theme::WHITE.a(0.67))
            .child(cell(230.).justify_start().child("Dungeon")).child(cell(100.).child("DPS")).child(cell(50.).child("Deaths")).child(cell(40.).child("Link"));
        let runs = state.encounters.iter().enumerate().map(|(index, run)| {
            let clicked: Encounter = run.clone();
            div().row().px(u(6.)).py(u(2.)).when(index % 2 == 1, |s| s.bg(theme::WHITE.a(0.03)))
                .child(cell(230.).flex_col().items_start().child(div().text_size(u(13.)).text_color(theme::MOONGOURD_ACCENT).child(run.boss.clone()))
                    .child(div().text_size(u(11.)).text_color(theme::MOONGOURD_FADED_ACCENT).child(run.dungeon.clone())))
                .child(cell(100.).child(grouped(run.dps))).child(cell(50.).text_color(theme::WHITE.a(0.6)).child(run.deaths.to_string()))
                .child(cell(40.).child(icon_button(index, "OpenLink", 21., theme::WHITE).on_click(act(move |t| moongourd::browse(t, &clicked)))))
        });
        let empty = state.encounters.is_empty();
        div().pt(u(5.)).pr(u(10.)).pb(u(10.)).opacity(appear(self.since)).child(div().col().rounded(u(2.)).overflow_hidden().bg(theme::MOONGOURD_BACKGROUND).drop_shadow().child(title)
            .when(!empty, |s| s.child(heads).children(runs))
            .when(empty, |s| s.child(div().flex().justify_center().p(u(5.)).border_t_2().border_color(theme::MOONGOURD_ACCENT).text_center().text_color(theme::WHITE.a(0.33)).child(state.text.clone()))))
            .into_any_element()
    }
    fn scene(t: &mut Tcc, name: &str) {
        let run = |boss: &str, dungeon: &str, dps, deaths| Encounter { boss: boss.into(), dungeon: dungeon.into(), dps, deaths, ..Encounter::default() };
        t.interop.moongourd.player = "Some.Player".into();
        if name == "empty" { return; }
        t.interop.moongourd.encounters = vec![run("Killian", "Antaroth's Abyss (Hard)", 12_345_678, 0), run("Hellgrammite", "Rift's Edge", 9_876_543, 2), run("Lakan", "Bahaar's Sanctum", 987_654, 1)];
    }
}
/// `N0`: thousands apart.
fn grouped(number: i64) -> String {
    let digits = number.unsigned_abs().to_string();
    let mut text = String::from(if number < 0 { "-" } else { "" });
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index) % 3 == 0 { text.push(','); }
        text.push(digit);
    }
    text
}
#[cfg(test)]
mod tests {
    #[test]
    fn thousands_are_apart() { assert_eq!([0, 999, 1000, -1234567].map(super::grouped), ["0", "999", "1,000", "-1,234,567"]); }
}
