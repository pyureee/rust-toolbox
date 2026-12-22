//! "Class window settings".
use super::common::*;
use crate::ui::*;
use gpui::{prelude::*, *};
use toolbox_tcc::{enums::WarriorEdgeMode, settings::ClassWindow, Class, Tcc, WindowId};

pub fn page(t: &Tcc, _: &Scrolling) -> Page {
    let (s, id) = (&t.settings.class_window_settings, WindowId::Class);
    let on = |name, value: bool, field: fn(&mut ClassWindow) -> &mut bool|
        tick_row(name, value, move |on, t| t.edit_settings(|s| *field(&mut s.class_window_settings) = on)).enabled(s.enabled);
    let class = |class: Class, rows: Vec<AnyElement>| div().id(class.name()).col().flex_none().child(class_section(class)).child(div().col().mr(u(15.)).children(rows));
    Page {
        left: rows![general(t, id, USUAL), group("Actions", rows![center_one(id, s.enabled)])],
        right: rows![group("Specific settings", rows![
            on("Animate available skills", s.flash_available_skills, |s| &mut s.flash_available_skills),
            class(Class::Warrior, rows![
                on("Show Edge", s.warrior_show_edge, |s| &mut s.warrior_show_edge),
                choice_row("Edge mode", s.warrior_edge_mode, WarriorEdgeMode::ALL, WarriorEdgeMode::label,
                    |mode, t| t.edit_settings(|s| s.class_window_settings.warrior_edge_mode = mode)).enabled(s.enabled),
                on("Show Infuriate", s.warrior_show_infuriate, |s| &mut s.warrior_show_infuriate),
            ]),
            class(Class::Sorcerer, rows![on("Show elements", s.sorcerer_show_elements, |s| &mut s.sorcerer_show_elements)
                .note(&[Word::P("Hides element indicators from character window when class window is enabled.")])]),
            class(Class::Valkyrie, rows![
                on("Show Godsfall", s.valkyrie_show_godsfall, |s| &mut s.valkyrie_show_godsfall),
                on("Show Ragnarok", s.valkyrie_show_ragnarok, |s| &mut s.valkyrie_show_ragnarok),
            ]),
        ])],
    }
}
