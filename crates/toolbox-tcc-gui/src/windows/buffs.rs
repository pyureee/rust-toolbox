//! The buff window (`AbnormalityWindow`): endless buffs, buffs and debuffs of the player in three rows.
use crate::{anim::Glide, frame::*, parts::abnormality::indicator, theme, ui::*};
use gpui::{prelude::*, *};
use toolbox_tcc::{buffs, AbnormalityDuration, FlowDirection, Tcc, WindowId};

/// The rows have this width whatever they hold: the saved place is the window's left edge.
const WIDTH: f32 = 1000.;
pub struct View { button: Glide }
impl Widget for View {
    const TITLE: &'static str = "Buff bar";
    const GAPS: bool = true;
    fn new(_: WindowId, _: &mut Context<Frame<Self>>) -> Self { Self { button: Glide::at(0.) } }
    fn render(&mut self, t: &mut Tcc, _: &mut Window, _: &mut Context<Frame<Self>>) -> AnyElement {
        let near = t.buffs.mouse_inside || t.buffs.open && t.now - t.buffs.left_at < buffs::CLOSE_AFTER_MS;
        self.button.go(if near { 1. } else { 0. }, 250);
        let to_left = t.settings.buff_window_settings.direction == FlowDirection::RightToLeft;
        let button = div().id("configure").p(u(2.)).size(u(18.)).center().rounded(u(1.)).border_1().border_color(theme::REVAMP_BORDER).bg(theme::REVAMP_BACKGROUND)
            .cursor_pointer().hover(|s| s.bg(theme::REVAMP_BACKGROUND.mix(theme::WHITE, 0.1))).tip("Configure buffs")
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()).on_click(act(buffs::configure))
            .child(icon("Settings", theme::WHITE).size(u(12.)));
        let visible = self.button.value();
        let me = &t.game.me;
        div().id("buffs").col().w(u(WIDTH)).on_hover(|inside, _, cx| { let inside = *inside; crate::hub::with(cx, |t| buffs::hover(t, inside)); })
            .child(div().flex().when(to_left, |s| s.flex_row_reverse()).h(u(18.)).m(u(3.)).when(visible > 0.01, |s| s.child(solid(button).opacity(visible))))
            .child(row("endless", &me.inf_buffs, t, to_left).mb(u(-10.)))
            .child(row("buffs", &me.buffs, t, to_left))
            .child(row("debuffs", &me.debuffs, t, to_left))
            .into_any_element()
    }
    fn animating(&self, t: &Tcc) -> Option<u64> {
        if self.button.running() { return Some(33); }
        // The original moves a slice once a second, and ten times a second in the last 20.
        buffs::mine(t).filter(|effect| !effect.is_hidden && !effect.endless() && effect.left_ms(t.now) > 0)
            .map(|effect| if effect.left_ms(t.now) > 20_000 { 900 } else { 100 }).min()
    }
    fn scene(t: &mut Tcc, name: &str) { scene::fill(t, name); }
}
fn row(name: &'static str, effects: &[AbnormalityDuration], t: &Tcc, to_left: bool) -> Div {
    let overlap = t.settings.buff_window_settings.overlap as f32;
    div().flex().flex_none().items_start().h(u(50.)).mx(u(10.)).when(to_left, |s| s.flex_row_reverse())
        .children(buffs::row(effects).into_iter().enumerate().map(|(at, effect)| {
            // Each one slides over the one before it.
            solid(indicator((name, effect.abnormality.id as usize), effect, 32., t)).flex_none()
                .when(at > 0 && overlap != 0., |s| if to_left { s.mr(u(-overlap)) } else { s.ml(u(-overlap)) })
        }))
}
pub(crate) mod scene {
    use super::*;
    use std::sync::Arc;
    use toolbox_tcc::{Abnormality, AbnormalityType::{self, *}, ControlShape};
    /// Made-up effects with real icons: `(id, name, kind, icon, seconds)`; 0 seconds is endless.
    const EFFECTS: &[(u32, &str, AbnormalityType, &str, u32)] = &[
        (4830, "Nostrum of Energy", Buff, "icon_status.aura_of_wind_tex", 0), (999, "Titanic Favor", Special, "icon_status.archerspirit_tex", 0),
        (100800, "Deadly Gamble", Buff, "icon_status.angerwarrior_tex", 17), (6001, "Edge of the World", Special, "icon_status.baharrforce_tex", 45),
        (805800, "Energy Stars", Buff, "icon_crest.crestactiveattackup_tex", 720), (47, "Bleeding", DOT, "icon_crest.crestactivehprecoveryup_tex", 9),
        (48, "Slowed", Debuff, "icon_crest.crestactivedefencedown_tex", 30), (49, "Stunned", Stun, "icon_crest.crestactivereactionup_tex", 2),
    ];
    pub fn effect(at: usize, now: i64) -> AbnormalityDuration {
        let (id, name, kind, icon, seconds) = EFFECTS[at % EFFECTS.len()];
        let ab = Abnormality { id, name: name.into(), kind, icon: icon.into(), is_show: true, is_buff: matches!(kind, Buff | Special), infinity: seconds == 0,
            tooltip: "Increases Power by $H_W_GOOD25%$COLOR_END.$BRTakes $H_W_BAD3%$COLOR_END of the total HP every 5 seconds, as long as the enemy is near.".into(), ..Default::default() };
        let length = if seconds == 0 { i32::MAX as u32 } else { seconds * 1500 };
        let mut effect = AbnormalityDuration::new(Arc::new(ab), length, 1 + (at as i32 % 3) * 5, 1, true, false, now - 500 * seconds as i64);
        effect.is_hidden = false;
        effect
    }
    pub fn fill(t: &mut Tcc, name: &str) {
        let now = t.now;
        for at in 0..EFFECTS.len() {
            let (effect, me) = (effect(at, now), &mut t.game.me);
            if effect.abnormality.is_debuff() { &mut me.debuffs } else if effect.endless() { &mut me.inf_buffs } else { &mut me.buffs }.push(effect);
        }
        if name.contains("square") { t.settings.abnormality_shape = ControlShape::Square; }
        if name.contains("left") { t.settings.buff_window_settings.direction = FlowDirection::LeftToRight; }
        if name.contains("overlap") { t.settings.buff_window_settings.overlap = 8.; }
        if name.contains("mouse") { buffs::hover(t, true); }
    }
}
