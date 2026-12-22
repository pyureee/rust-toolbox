//! `BerserkerLayout`, which changes while Unleash is on.
use super::pieces::*;
use crate::{draw::Outline, parts::skill};
use gpui::*;
use toolbox_tcc::{class::{berserker::Berserker, Layout}, Class, Tcc};

pub fn draw(class: &Berserker, t: &Tcc, _window: &mut Window) -> AnyElement {
    let with_effect = |id: &'static str, part| skill::with_effect(id, part, Outline::Rhomb, 65., t);
    let board = Board::around_cell([50., 20., 50., 90.])
        .put(0., 0., 101., 99., backdrop("char_window_bg.png", 101.)).put(0., 0., 65., 65., with_effect("unleash", &class.unleash));
    if !class.is_unleash_on {
        return board.plate(-45., 45., 51., Under::Wide, 1.).put(-45., 45., 65., 65., with_effect("rage", &class.fiery_rage))
            .plate(45., 45., 51., Under::Wide, 1.).put(45., 45., 65., 65., with_effect("bloodlust", &class.bloodlust)).done();
    }
    board.plate(0., 90., 51., Under::Wide, 1.).put(0., 90., 65., 65., with_effect("beast", &class.beast_fury))
        .plate(-45., 45., 51., Under::Wide, 1.).put(-45., 45., 71., 71., stack_counter("dexter", &class.dexter.icon, &class.dexter_sinister_stacks, 1., t.now))
        .plate(45., 45., 51., Under::Wide, 1.).put(45., 45., 71., 71., stack_counter("rampage", &class.rampage.icon, &class.rampage_stacks, 1., t.now)).done()
}
/// `default`, `unleash`.
pub fn scene(t: &mut Tcc, name: &str) {
    super::log_in(t, Class::Berserker, &[(80600, "icon_skills.ferociouswill_tex"), (210200, "icon_skills.fury_tex"), (330100, "icon_skills.berserk_tex"),
        (340100, "icon_skills.rapidattack_tex"), (360100, "icon_skills.downblow_tex"), (370100, "icon_skills.rage_tex")], &[]);
    let now = t.now;
    let Layout::Berserker(class) = &mut t.class.layout else { return };
    class.fiery_rage.cooldown.start(60_000, now - 9000);
    if name != "unleash" { return; }
    class.is_unleash_on = true;
    class.unleash.effect.start(20_000, now - 4000);
    class.dexter_sinister_stacks.run(6, 8000, now - 2000);
    class.rampage_stacks.run(10, 8000, now - 500);
}
