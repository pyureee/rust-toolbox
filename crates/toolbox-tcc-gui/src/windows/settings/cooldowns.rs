//! "Cooldown window settings".
use super::common::*;
use crate::{theme, ui::*};
use gpui::prelude::*;
use toolbox_tcc::{enums::*, Tcc, WindowId};

pub fn page(t: &Tcc, _: &Scrolling) -> Page {
    let (s, id) = (&t.settings.cooldown_window_settings, WindowId::Cooldowns);
    Page {
        left: rows![general(t, id, USUAL), group("Actions", rows![center_one(id, s.enabled)])],
        right: rows![group("Specific settings", rows![
            tick_row("Show items cooldown", s.show_items, |on, t| t.edit_settings(|s| s.cooldown_window_settings.show_items = on)).enabled(s.enabled),
            choice_row("Cooldown bar mode", s.mode, CooldownBarMode::ALL, CooldownBarMode::label, |mode, t| t.edit_settings(|s| s.cooldown_window_settings.mode = mode))
                .note(&[Word::P("Switch between "), Word::B(theme::HP, "normal"), Word::P(" layout (skills only visible when in cooldown) and "),
                    Word::B(theme::TCC_NORMAL_GRADIENT0, "fixed"), Word::P(" layout (chosen in the skill settings)\n\n"), Word::C(WARN, "Warning:"),
                    Word::P(" changing this will cause any running skill to not be showed in the new mode until it is used again.")]).enabled(s.enabled),
            choice_row("Skills shape", t.settings.skill_shape, ControlShape::ALL, ControlShape::label, |shape, t| t.edit_settings(|s| s.skill_shape = shape)).enabled(s.enabled),
        ])],
    }
}
