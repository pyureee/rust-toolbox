//! "NPC window settings", with the monsters that are never shown.
use super::common::*;
use crate::ui::*;
use gpui::{prelude::*, *};
use toolbox_tcc::{db::{self, Monster}, enums::EnrageLabelMode, Tcc, WindowId};

pub fn page(t: &Tcc, scrolling: &Scrolling) -> Page {
    let (s, id) = (&t.settings.npc_window_settings, WindowId::Boss);
    let hidden = t.db.hidden_monsters();
    let list = scroll("monsters", &scrolling.monsters, div().col().pr(u(10.)).children(hidden.into_iter().map(|monster| hidden_monster(monster, s.enabled)))).h(u(290.));
    Page {
        left: rows![general(t, id, WITH_GAME_UI), group("Actions", rows![center_one(id, s.enabled)])],
        right: rows![
            group("Specific settings", rows![
                tick_row("Hide adds", s.hide_adds, |on, t| t.edit_settings(|s| s.npc_window_settings.hide_adds = on)).enabled(s.enabled)
                    .note(&[Word::P("Hides the adds column which shows all the mobs not marked as bosses and having small bar indicator.")]),
                tick_row("Accurate HP detection", s.accurate_hp, |on, t| t.edit_settings(|s| s.npc_window_settings.accurate_hp = on)).enabled(s.enabled)
                    .note(&[Word::P("Use more accurate enemy HP detection, allowing to detect HP changes to mobs not hit by the user. "),
                        Word::P("It requires more CPU power and may slow down TCC in crowded areas in which many people hit many mobs.")]),
                choice_row("Enrage label mode", s.enrage_label_mode, EnrageLabelMode::ALL, EnrageLabelMode::label,
                    |mode, t| t.edit_settings(|s| s.npc_window_settings.enrage_label_mode = mode)).enabled(s.enabled),
            ]),
            group("Blacklisted monsters", rows![list]),
        ],
    }
}
/// A monster that is hidden; taking the tick away shows it again.
fn hidden_monster(monster: &Monster, enabled: bool) -> Stateful<Div> {
    let (zone, template) = (monster.zone, monster.template);
    let face = if monster.is_boss { "kr_boss_icon_full.png" } else { "kr_mob_icon.png" };
    div().id(SharedString::from(format!("{zone}/{template}"))).row().flex_none()
        .child(div().w(u(40.)).h(u(36.)).flex_none().center().overflow_hidden().child(picture(face).max_w(u(40.)).max_h(u(36.)).object_fit(ObjectFit::Contain)))
        .child(div().flex_1().min_w_0().child(tick_row(monster.name.clone(), true, move |hidden, t| { db::edit_hidden(t, zone, template, hidden); t.touch(WindowId::Settings); }).enabled(enabled)))
}
