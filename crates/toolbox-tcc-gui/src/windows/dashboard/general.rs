//! The first page (`GenericInfoView`): credits, quests and marks of every character.
use super::{pieces::{Line, *}, View};
use crate::{anim::Glide, dialog::Sheet, theme::{self, Color}, ui::*};
use gpui::{prelude::*, *};
use toolbox_tcc::{dashboard, game::{Character, GuardianInfo, VanguardInfo}, Tcc};

/// The bars of a row, in the order `parts` gives them.
const COLORS: [Color; 8] = [theme::ASSAULT_STANCE, theme::TIER5_DUNGEON, theme::ASSAULT_STANCE_DARK, theme::DEFENSIVE_STANCE, theme::DEFENSIVE_STANCE_DARK, theme::TIER3_DUNGEON,
    theme::RAGE_DARK, theme::SILVER];
fn parts(c: &Character) -> [f32; 8] {
    let part = |value: i32, max: i32| toolbox_tcc::text::factor(value as f64, max as f64) as f32;
    let (v, g) = (&c.vanguard_info, &c.guardian_info);
    [part(v.credits, VanguardInfo::MAX_CREDITS), part(v.dailies_done, VanguardInfo::MAX_DAILIES), part(v.weeklies_done, v.weeklies_max), part(g.claimed, GuardianInfo::MAX_DAILIES),
        part(g.credits, GuardianInfo::MAX_CREDITS), c.dragonwing_scales_factor() as f32, c.dragon_scroll_factor() as f32, c.elleon_marks_factor() as f32]
}
impl View {
    pub(super) fn general(&mut self, t: &Tcc, cx: &mut Context<Sheet<Self>>) -> AnyElement {
        let characters = dashboard::characters(t, false);
        for c in &characters {
            for (at, part) in parts(c).into_iter().enumerate() {
                let still = self.still;
                // `RectangleBarGauge`: one after the other when they appear, quicker when a number changes.
                match self.bars.get_mut(&(c.id, at)) {
                    Some(bar) => bar.go(part, 250),
                    None => { let mut bar = Glide::at(if still { part } else { 0. }); bar.go(part, 350 + at as u64 * 40); self.bars.insert((c.id, at), bar); }
                }
            }
        }
        let ids: Vec<u32> = characters.iter().map(|c| c.id).collect();
        let marks = dashboard::show_elleon_marks(t);
        let title = |name: &'static str, width: f32| div().flex_none().w(u(width)).mx(u(6.)).text_center().child(name);
        let thin = |name: &'static str| div().font_weight(FontWeight::THIN).child(name);
        let sum = |number: fn(&Character) -> i32| div().ml(u(10.)).w(u(60.)).child(dashboard::total(t, number).to_string());
        div().flex_1().min_h_0().w_full().col()
            .child(div().row().flex_none().h(u(16.)).mx(u(5.)).pl(u(180.)).opacity(0.5).text_color(TEXT).child(title("Vanguard credits", 180.)).child(title("Vanguard quests", 180.))
                .child(title("Guardian Legion", 180.)).child(title("Dragon scales", 100.)).when(marks, |s| s.child(title("Elleon Marks", 100.))))
            .child(panel().flex_1().min_h_0().col().overflow_hidden().child(separator(LINE))
                .child(long_list("characters", ids.len(), &self.rows.clone(), cx, move |view, at, t, _| {
                    let c = t.game.account.character(*ids.get(at)?)?;
                    let current = t.game.account.current == Some(c.id);
                    Some(character_row(current).child(character_name(c, current, false)).child(view.numbers(c, marks)).into_any_element())
                })))
            .child(div().row().flex_none().h(u(30.)).opacity(0.7).text_size(u(14.)).text_color(TEXT)
                .child(div().w(u(180.)).pl(u(36.)).text_size(u(17.)).child("Total"))
                .child(thin("Vanguard credits:").ml(u(30.))).child(sum(|c| c.vanguard_info.credits))
                .child(thin("Guardian credits:").ml(u(210.))).child(sum(|c| c.guardian_info.credits))
                .when(marks, |s| s.child(thin("Marks:").ml(u(145.))).child(sum(|c| c.elleon_marks))))
            .into_any_element()
    }
    /// `GeneralCharDataTemplate`.
    fn numbers(&self, c: &Character, marks: bool) -> Div {
        let id = c.id;
        let bar = |at: usize, height: f32, width: f32, shift: f32| gauge(self.bars.get(&(id, at)).map_or(0., Glide::value), height, COLORS[at]).w(u(width)).ml(u(shift));
        let place = |name: &'static str, width: f32| div().id((name, id as usize)).relative().flex_none().h_full().w(u(width + 12.)).px(u(6.)).col().justify_center().pt(u(8.));
        let number = || div().absolute().right(u(10.)).top(u(2.)).row().whitespace_nowrap().text_size(u(9.)).line_height(u(11.)).text_color(pale(9));
        let faint = |text: String| div().text_color(pale(5)).child(text);
        let (v, g) = (&c.vanguard_info, &c.guardian_info);
        div().row().h(u(30.))
            .child(place("vanguard credits", 180.).child(bar(0, 7., 180., 0.)).child(number().child(v.credits.to_string()))
                .tip_bare(character_tip(id, "'s Vanguard Initiative credits info", |c| vec![Line::new("Credits", c.vanguard_info.credits, VanguardInfo::MAX_CREDITS, theme::ASSAULT_STANCE)])))
            .child(place("vanguard quests", 180.).child(bar(1, 3., 180., 4.)).child(bar(2, 3., 180., 0.).mt(u(1.)))
                .child(number().child(v.dailies_done.to_string()).child(faint(format!(" - {}", v.weeklies_done))))
                .tip_bare(character_tip(id, "'s Vanguard Initiative quests info", |c| { let v = &c.vanguard_info; vec![
                    Line::new("Daily quests", v.dailies_done, VanguardInfo::MAX_DAILIES, theme::TIER5_DUNGEON), Line::new("Weekly quests", v.weeklies_done, v.weeklies_max, theme::ASSAULT_STANCE_DARK)] })))
            .child(place("guardian", 180.).child(bar(3, 4., 180., 2.)).child(bar(4, 2., 180., -1.).mt(u(1.)))
                .child(number().child(g.claimed.to_string()).child(faint("/".into())).child(g.cleared.to_string()).child(faint(g.credits.to_string()).min_w(u(30.)).text_right()))
                .tip_bare(character_tip(id, "'s Guardian Legion info", |c| { let g = &c.guardian_info; vec![Line::new("Claimed quests", g.claimed, GuardianInfo::MAX_DAILIES, theme::DEFENSIVE_STANCE),
                    Line::new("Cleared quests", g.cleared, GuardianInfo::MAX_DAILIES, theme::DEFENSIVE_STANCE), Line::new("Credits", g.credits, GuardianInfo::MAX_CREDITS, theme::DEFENSIVE_STANCE_DARK)] })))
            .child(place("scales", 100.).child(bar(5, 3., 100., 0.)).child(bar(6, 3., 100., -3.).mt(u(1.))).child(number().child(c.dragonwing_scales.to_string()))
                .tip_bare(character_tip(id, "'s inventory info", |c| vec![Line::new("Dragonwing scales", c.dragonwing_scales, 10, theme::TIER3_DUNGEON),
                    Line::new("Dragon Scroll Pieces", c.pieces_of_dragon_scroll, 40, theme::RAGE_DARK)])))
            .when(marks, |s| s.child(place("marks", 100.).child(bar(7, 7., 100., 0.)).child(number().child(c.elleon_marks.to_string()))
                .tip_bare(character_tip(id, "'s inventory info", |c| vec![Line::new("Elleon Marks", c.elleon_marks, 1000, theme::SILVER)]))))
    }
}
