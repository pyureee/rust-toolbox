//! "Character window settings".
use super::common::*;
use crate::ui::*;
use gpui::prelude::*;
use toolbox_tcc::{settings::CharacterWindow, Tcc, WindowId};

pub fn page(t: &Tcc, _: &Scrolling) -> Page {
    let (s, id) = (&t.settings.character_window_settings, WindowId::Character);
    let on = |name, value: bool, field: fn(&mut CharacterWindow) -> &mut bool|
        tick_row(name, value, move |on, t| t.edit_settings(|s| *field(&mut s.character_window_settings) = on)).enabled(s.enabled);
    Page {
        left: rows![general(t, id, USUAL), group("Actions", rows![center_one(id, s.enabled), open("Choose custom laurel", WindowId::LaurelSelection)])],
        right: rows![group("Specific settings", rows![
            on("Compact mode", s.compact_mode, |s| &mut s.compact_mode),
            on("Show stamina", s.show_stamina, |s| &mut s.show_stamina).note(&[Word::P("Shows stamina amount around class logo.")]),
            on("Show Sorcerer elements", s.sorcerer_show_elements, |s| &mut s.sorcerer_show_elements),
            on("Show Warrior edge", s.warrior_show_edge, |s| &mut s.warrior_show_edge),
        ])],
    }
}
