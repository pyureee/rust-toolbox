//! The big gauge of a boss (`BossGage`).
use super::{paint::*, text, Look};
use crate::{draw::shape, parts::abnormality::indicator, theme::{self, Color}, ui::*};
use gpui::{prelude::*, *};
use toolbox_tcc::{npc::{grouped, target_of, Npc}, AggroCircle, Class, Species, Tcc};

const GAGE: f32 = 520.;
/// Everything right of the rhomb starts here.
const LEFT: f32 = 50.;
/// The middle of the rhomb, and from there to its corners: a square of 38 on its corner.
const RHOMB: (f32, f32, f32) = (31., 43.5, 26.87);
const BAR_TOP: f32 = 45.;
const EDGE_WHITE: Color = Color(0xFFFF_FF55);

pub fn gage(npc: &Npc, look: &Look, t: &Tcc) -> Div {
    let time = npc.timer.as_ref().and_then(|timer| timer.factor(t.now));
    // The free space at the ends of the bar grows with its height, or the leaning ends would touch the rhomb.
    let (gap, bar_height) = if time.is_some() { (4., 17.) } else { (6., 12.) };
    let right = LEFT + GAGE + 2. * gap;
    let ink = Ink { hp: look.hp.value(), alive: npc.hp > 0., mark: look.mark.value(), enraged: npc.enraged, stripes: npc.history.clone(), time: time.map(|part| part as f32),
        left: LEFT + gap, height: bar_height, small: (npc.pattern.duration != 0).then(|| (right - 90., npc.enrage_bar(t.now) as f32)) };
    div().flex_none().opacity(1. - npc.farewell(t.now) as f32 * 0.5).col().w(u(right + 6.))
        .child(div().relative().flex_none().h(u(BAR_TOP + bar_height + 12.))
            .child(shape(move |bounds, window| ink.paint(bounds, window)).cover())
            .when(!npc.enraged, |s| s.child(picture("kr_boss_icon.png").absolute().left(u(RHOMB.0 - 24.5)).top(u(RHOMB.1 + 2. - 25.)).size(u(50.)).object_fit(ObjectFit::ScaleDown)))
            .child(text(npc.enrage_timer(t.now), 21.).absolute().left(u(RHOMB.0 - 25.)).top(u(28.5)).w(u(50.)).text_center().text_color(theme::WHITE))
            .child(title(npc, t))
            .child(numbers(npc, right - LEFT - 9., t)))
        .when(!npc.effects.is_empty(), |s| s.child(div().flex().flex_wrap().items_start().ml(u(40.)).mt(u(-10.)).max_w(u(500.))
            .children(npc.effects.iter().map(|effect| indicator(("effect", effect.abnormality.id as usize), effect, 30., t).m(u(2.))))))
}

/// Kind, name and whom it looks at.
fn title(npc: &Npc, t: &Tcc) -> Div {
    let (target, class) = target_of(t, npc);
    div().absolute().left(u(LEFT)).top(u(-2.)).col()
        .child(shadowed(if npc.species == Species::Unknown { "" } else { npc.species.label() }).h(u(12.)).line_height(u(12.)).text_size(u(10.)).text_color(Color::rgb(0xAAAAAA)))
        .child(div().row().h(u(22.)).mt(u(-4.)).line_height(u(22.))
            .child(shadowed(npc.name.clone()).text_size(u(18.)).text_color(theme::WHITE.a(0.8)))
            .child(div().flex_none().w(u(10.)).h(u(10.)).mx(u(10.)).when(npc.aggro != AggroCircle::None, |s| {
                let color = if npc.aggro == AggroCircle::Main { theme::GOLD } else { theme::TWITCH };
                s.child(crate::draw::polygon(&[(0., 0.), (1., 0.5), (0., 1.)], color).size_full())
            }))
            .child(div().flex_none().size(u(14.)).mr(u(4.)).when(class != Class::None, |s| s.child(icon(&format!("Class{}", class.name()), Color::rgb(0xCCCCCC)).size_full())))
            .child(div().max_w(u(200.)).overflow_hidden().text_size(u(13.)).text_color(theme::WHITE.a(0.8)).child(shadowed(target.to_owned()))))
}
/// Health on the left, the percentage in the middle, the next rage on the right.
fn numbers(npc: &Npc, width: f32, t: &Tcc) -> Div {
    let known = npc.shows_hp();
    let (hp, max) = if known { (grouped(npc.hp), grouped(npc.max_hp)) } else { ("?".into(), "?".into()) };
    let (whole, part) = if known { split_percentage(npc.percentage()) } else { ("?".into(), "??".into()) };
    let faint = theme::WHITE.a(0.4667);
    let size = |size: f32, color: Color, value: String| shadowed(value).text_size(u(size)).text_color(color);
    div().absolute().left(u(LEFT + 9.)).top(u(19.)).w(u(width)).h(u(28.)).font_weight(FontWeight::SEMIBOLD)
        .child(div().absolute().left(u(4.)).top(u(8.4)).h(u(15.6)).line_height(u(15.6)).flex()
            .child(size(13., theme::WHITE.a(0.8), format!("{hp} "))).child(size(13., EDGE_WHITE, format!("/ {max}"))))
        .child(div().absolute().left_0().right_0().top(u(4.)).h(u(24.)).line_height(u(24.)).flex().items_baseline().justify_center()
            .child(size(20., theme::WHITE, whole)).child(size(18., faint, format!(".{part} %"))))
        .when(npc.pattern.duration != 0, |s| s.child(
            text(String::new(), 16.).absolute().right(u(105.)).top(u(4.8)).w(u(70.)).flex().justify_end()
                .child(size(16., theme::WHITE.a(0.6667), npc.enrage_label(t.settings.npc_window_settings.enrage_label_mode, t.now)))))
}
/// `MainPercInt` and `MainPercDec`: never rounded up to the next whole percent.
fn split_percentage(percentage: f64) -> (String, String) { (format!("{}", percentage.floor() as i64), format!("{:02.0}", (percentage % 1. * 100.).min(99.))) }

/// What the bars look like right now.
struct Ink { hp: f32, alive: bool, mark: f32, enraged: bool, stripes: Vec<(f64, f64)>, time: Option<f32>, left: f32, height: f32, small: Option<(f32, f32)> }
impl Ink {
    fn paint(self, bounds: Bounds<Pixels>, window: &mut Window) {
        let colours = if self.enraged { (theme::TCC_RED_GRADIENT0, theme::TCC_RED_GRADIENT1) } else { (theme::TCC_NORMAL_GRADIENT0, theme::TCC_NORMAL_GRADIENT1) };
        let mut pen = Pen::new(bounds, window, BAR_TOP + self.height / 2.);
        let (x, y, reach) = RHOMB;
        if self.enraged {
            // A red glow around a red rhomb that gets darker below.
            for (grow, strength) in [(15., 0.05), (12., 0.07), (9., 0.1), (6., 0.13), (3., 0.17)] { pen.rhomb(x, y, reach + grow, theme::HP_LIGHT.a(strength)); }
            pen.rhomb(x, y, reach, linear_gradient(180., linear_color_stop(Hsla::from(theme::HP), 0.3), linear_color_stop(Hsla::from(theme::BLACK), 1.5)));
            pen.rhomb_edge(x, y, reach, 2., theme::WHITE);
        } else {
            pen.rhomb(x, y, reach, theme::REVAMP_BACKGROUND);
            pen.rhomb_edge(x, y, reach, 2., theme::REVAMP_BORDER);
        }

        // ---- health
        let (left, top) = (self.left, BAR_TOP + 2.);
        pen.framed_bar(left - 4., BAR_TOP, GAGE + 8., self.height, 2., theme::REVAMP_BACKGROUND, theme::REVAMP_BORDER);
        pen.bar(left, top, GAGE, 8., theme::WHITE.a(0.0667));
        pen.gradient_bar(left, top, GAGE * self.hp, 8., colours, false);
        for (start, end) in &self.stripes {
            pen.bar(left + GAGE * *end as f32 / 100., top, GAGE * (start - end) as f32 / 100., 8., theme::TCC_RED_GRADIENT1.a(0.4));
        }
        if !self.enraged {
            let at = left - 5. + GAGE * self.mark / 100.;
            for grow in [6., 4., 2.] { pen.bar(at - grow, BAR_TOP - 1. - grow, 8. + 2. * grow, 14. + 2. * grow, theme::BLACK.a(0.12)); }
            for edge in [0., 6.] { pen.bar(at + edge, BAR_TOP - 1., 2., 14., theme::BLACK.a(0.4)); }
            pen.gradient_bar(at + 2., BAR_TOP - 1., 4., 14., (theme::TCC_WHITE_GRADIENT0, theme::TCC_WHITE_GRADIENT1), false);
        }
        if self.alive {
            let end = left + GAGE * self.hp;
            pen.bar(end - 4., top, 2., 8., theme::BLACK.a(0.3333));
            pen.bar(end - 2., top, 2., 8., theme::WHITE);
        }
        for line in 1..20 {
            let (length, strength) = match line { 10 => (8., 1.), line if line % 2 == 0 => (6., 0.6667), _ => (4., 0.6667) };
            pen.bar(left + 26. * line as f32 - 0.5, top + 4. - length / 2., 1., length, theme::WHITE.a(strength));
        }

        // ---- the time left for the fight
        if let Some(time) = self.time {
            let (top, end) = (BAR_TOP + 11., left + GAGE * time);
            pen.gradient_bar(left, top, GAGE * time, 4., (theme::TCC_YELLOW_GRADIENT0, theme::TCC_YELLOW_GRADIENT1), true);
            pen.bar(end - 3., top, 3., 4., theme::WHITE.a(0.8));
        }

        // ---- until the next rage, or until this one is over
        if let Some((left, part)) = self.small {
            pen.pivot = 29.;
            pen.framed_bar(left, 29., 96., 9., 2., theme::REVAMP_BACKGROUND, theme::REVAMP_BORDER);
            pen.gradient_bar(left + 3., 31., 90. * part, 5., colours, false);
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn percentages_are_cut_not_rounded() {
        for (value, whole, part) in [(100., "100", "00"), (45.678, "45", "68"), (12.999, "12", "99"), (0.04, "0", "04")] {
            assert_eq!(super::split_percentage(value), (whole.to_owned(), part.to_owned()));
        }
    }
}
